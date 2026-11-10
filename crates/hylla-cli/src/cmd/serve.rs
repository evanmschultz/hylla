//! `hylla serve` — serves the Hylla MCP surface over stdio.
//!
//! **STDOUT PROTOCOL PURITY** (this build unit's acceptance criterion):
//! while serving, stdout must carry ONLY the MCP JSON-RPC stream `rmcp`'s
//! stdio transport writes. The sink is not a decision any argument reaches:
//! [`crate::host`] passes a compiled `LogSink::Stderr` literal, so there is no
//! argument-derived value that could name stdout. It installs the seam before
//! it parses the CLI, which is also why records emitted DURING parse land on
//! stderr rather than ahead of a subscriber. This is why
//! [`run`] returns `Result<(), anyhow::Error>` rather than a
//! [`crate::report::Report`]: `cmd::run`'s dispatcher (see its doc) never
//! calls `Report::print` for `serve`, so nothing this crate writes can ever
//! land on stdout during (or after) a serve session.

use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::Context;
use clap::Args;
use hylla_mcp::tools::card::{BOARD_DATA_FAILED, DRIFT_TO_AN_AGENT};
use hylla_mcp::tools::workflow_run::{
    WaitingGate, WorkflowControl, WorkflowControlError, WorkflowControlFuture, WorkflowRefusal,
    WorkflowResumeParams, WorkflowRunOutput, WorkflowRunParams,
};
use hylla_mcp::{
    AuthorityBinding, CardPin, HyllaServer, McpError, ScopeBinding, ShadowSessionIdentity,
    TrustGate, VersionPin, VersionRange,
};
use hylla_work::WorkGraph;

use crate::cmd::common;

/// Who the work graph records as writing the board rows of a run driven over MCP.
const PROJECTION_AUTHOR: &str = "hylla serve";

/// What an agent reads of a run that hit an error and went unaudited. An audit error's own words
/// can name an agent run, a tool call and stored row text, and a drive's can name a card's row, so
/// those words go to the server log and this names no row.
const UNAUDITED_TO_AN_AGENT: &str =
    "the workflow run hit an error and went unaudited; the server log has the detail";

/// `hylla_workflow_{run,resume}` over the runtime's declared-run path. Lives in the binary
/// because `hylla-mcp` must reach no crate holding the capability mint.
struct RuntimeWorkflowControl(hylla_runtime::run::DeclaredRunHost);

impl RuntimeWorkflowControl {
    fn output(report: hylla_workflow::RunReport) -> WorkflowRunOutput {
        use hylla_workflow::RunStatus;
        let status = match report.status {
            RunStatus::Completed => "completed",
            RunStatus::Failed => "failed",
            RunStatus::Cancelled => "cancelled",
            RunStatus::Suspended => "suspended",
        };
        WorkflowRunOutput {
            run_id: report.run_id,
            status: status.to_owned(),
            error: report.error,
            suspended: report.suspended.map(|gate| WaitingGate {
                step_key: gate.step_key,
                recipient: gate.recipient,
                deadline_ms: gate.deadline_ms,
                waiting_event: gate.waiting_event.as_str().to_owned(),
            }),
        }
    }

    fn refusal(err: hylla_runtime::run::DeclaredRunError) -> WorkflowControlError {
        use hylla_runtime::RuntimeError;
        use hylla_runtime::admission::AdmissionError;
        use hylla_runtime::run::DeclaredRunError;
        use hylla_workflow::EngineError;
        // Cleanup must not erase the drive's disposition or change its refusal kind.
        let mut primary = &err;
        while let DeclaredRunError::DriveAndShutdown { primary: inner, .. } = primary {
            primary = inner;
        }
        let run = match primary {
            DeclaredRunError::Unaudited { report, .. }
            | DeclaredRunError::ReportShutdown { report, .. } => {
                Some(Self::output((**report).clone()))
            }
            DeclaredRunError::Unprojected(unprojected) => {
                Some(Self::output(unprojected.report.clone()))
            }
            DeclaredRunError::FailedUnaudited {
                report: Some(report),
                ..
            } => Some(Self::output((**report).clone())),
            DeclaredRunError::FailedUnaudited { run_id, source, .. } => Some(WorkflowRunOutput {
                run_id: run_id.clone(),
                status: Self::errored_status(source).to_owned(),
                error: None,
                suspended: None,
            }),
            _ => None,
        };
        let fault = Self::carried_work(&err).is_some_and(hylla_work::WorkError::is_raw_cas_fault);
        let refusal = match primary {
            DeclaredRunError::Unaudited { .. } | DeclaredRunError::FailedUnaudited { .. } => {
                WorkflowRefusal::Unaudited
            }
            _ if fault => WorkflowRefusal::ReadCannotComplete,
            DeclaredRunError::Admission(AdmissionError::Audit(_)) => WorkflowRefusal::Failed,
            DeclaredRunError::Admission(_) => WorkflowRefusal::NotAdmitted,
            DeclaredRunError::UnknownDefinition { .. } => WorkflowRefusal::UnknownDefinition,
            DeclaredRunError::Runtime(inner) => match inner.as_ref() {
                RuntimeError::Engine(EngineError::GateNotWaiting { .. }) => {
                    WorkflowRefusal::GateNotWaiting
                }
                RuntimeError::Engine(EngineError::GateExpired { .. }) => {
                    WorkflowRefusal::GateExpired
                }
                RuntimeError::Engine(EngineError::GateWorkflowMismatch { .. }) => {
                    WorkflowRefusal::GateMismatch
                }
                _ => WorkflowRefusal::Failed,
            },
            _ => WorkflowRefusal::Failed,
        };
        WorkflowControlError {
            refusal,
            message: Self::agent_words(err),
            run,
        }
    }

    /// The status of a run whose drive ended on an error and returned no report. The engine logs
    /// a run it started as failed, but a drive that cannot say whether it started may have left
    /// the run waiting, so that one claims no end.
    fn errored_status(audit: &hylla_runtime::run_audit::RunAuditError) -> &'static str {
        use hylla_runtime::run_audit::RunAuditError;
        if matches!(audit, RunAuditError::StartUnknown { .. }) {
            "unknown"
        } else {
            "failed"
        }
    }

    /// What an agent reads of a refused run. A drift's own words name a card's row, its version
    /// and what the other writer did, and a raw storage refusal's name a row and its detail, so an
    /// agent gets [`DRIFT_TO_AN_AGENT`] in their place, or [`BOARD_DATA_FAILED`] for a fault no
    /// read cures. A raw refusal's real error goes to the server log: this reply would otherwise
    /// be the only trace of a write out of retries or of broken stored history.
    ///
    /// A run that hit an error and also went unaudited reads [`UNAUDITED_TO_AN_AGENT`], whatever
    /// its drive ended on, and both failures go to the server log.
    fn agent_words(err: hylla_runtime::run::DeclaredRunError) -> String {
        use hylla_runtime::run::DeclaredRunError;
        if let DeclaredRunError::DriveAndShutdown { primary, shutdown } = err {
            tracing::error!(error = %shutdown, "a workflow's board embedding consumer failed to shut down");
            return Self::agent_words(*primary);
        }
        let work = Self::carried_work(&err);
        if let Some(work) = work.filter(|work| work.is_raw_cas_refusal()) {
            tracing::error!(error = %work, "a workflow's write was refused; the agent read only fixed words");
        }
        let fault = work.is_some_and(hylla_work::WorkError::is_raw_cas_fault);
        match err {
            DeclaredRunError::Work(work) if Self::reads_as_drift(&work) => {
                DRIFT_TO_AN_AGENT.to_owned()
            }
            DeclaredRunError::Runtime(drive) if Self::drifted(&drive) => {
                DRIFT_TO_AN_AGENT.to_owned()
            }
            DeclaredRunError::Unprojected(unprojected) if Self::drifted(&unprojected.error) => {
                DRIFT_TO_AN_AGENT.to_owned()
            }
            unaudited @ DeclaredRunError::FailedUnaudited { .. } => {
                let detail = format!("{:#}", anyhow::Error::new(unaudited));
                tracing::error!(error = %detail, "a workflow run went unaudited; the agent read only fixed words");
                UNAUDITED_TO_AN_AGENT.to_owned()
            }
            _ if fault => BOARD_DATA_FAILED.to_owned(),
            other => format!("{:#}", anyhow::Error::new(other)),
        }
    }

    /// The work-graph failure a refused run carries, if it carries one. Each carrier is matched
    /// by name, because a walk of `source()` finds none: a transparent layer forwards the
    /// `source()` of the error inside it and so skips that error. `FailedUnaudited` is no carrier
    /// here: it reads its own fixed words, and its log line holds its drive.
    fn carried_work(err: &hylla_runtime::run::DeclaredRunError) -> Option<&hylla_work::WorkError> {
        use hylla_runtime::run::DeclaredRunError;
        match err {
            DeclaredRunError::DriveAndShutdown { primary, .. } => Self::carried_work(primary),
            DeclaredRunError::Work(work) => Some(work),
            DeclaredRunError::Runtime(drive) => Self::projected_work(drive),
            DeclaredRunError::Unprojected(unprojected) => Self::projected_work(&unprojected.error),
            _ => None,
        }
    }

    /// The work-graph failure a drive's board projection ended on, if that ended it.
    fn projected_work(drive: &hylla_runtime::RuntimeError) -> Option<&hylla_work::WorkError> {
        use hylla_runtime::RuntimeError;
        use hylla_runtime::work_projection::ProjectionError;
        let RuntimeError::Projection(projection) = drive else {
            return None;
        };
        match &**projection {
            ProjectionError::Work(work) => Some(work),
            _ => None,
        }
    }

    /// Whether a drive ended on another writer moving a card its board projection was moving.
    fn drifted(drive: &hylla_runtime::RuntimeError) -> bool {
        Self::projected_work(drive).is_some_and(Self::reads_as_drift)
    }

    /// Whether an agent reads `work` as [`DRIFT_TO_AN_AGENT`], as the board tools say it.
    fn reads_as_drift(work: &hylla_work::WorkError) -> bool {
        matches!(work, hylla_work::WorkError::Drift { .. }) || work.is_raw_cas_race()
    }
}

impl WorkflowControl for RuntimeWorkflowControl {
    fn run(&self, params: WorkflowRunParams) -> WorkflowControlFuture<'_> {
        Box::pin(async move {
            hylla_runtime::run::run_declared(
                &self.0,
                &params.capability,
                &params.workflow_id,
                &params.artifact_id,
                &params.branch,
                params.snapshot,
                params.hook_seed,
            )
            .await
            .map(Self::output)
            .map_err(Self::refusal)
        })
    }

    fn resume(&self, params: WorkflowResumeParams) -> WorkflowControlFuture<'_> {
        Box::pin(async move {
            hylla_runtime::run::resume_declared(
                &self.0,
                &params.capability,
                &params.run_id,
                &params.gate,
                params.answer,
                params.hook_seed,
            )
            .await
            .map(Self::output)
            .map_err(Self::refusal)
        })
    }
}

/// The per-spawn AUTHORITY tuple `hylla serve` may bind (SPEC §3.1.3,
/// HYLLA.md §14.1). ATOMIC: supply all of `--artifact-id` + `--branch` +
/// `--version-pin` to serve a BOUND surface, or none to serve UNRESTRICTED — a
/// partial subset fails LOUD before storage/server startup (see [`run`]). This
/// is what W9-spawned upstreams pass; manual unrestricted serving stays the
/// default when the tuple is omitted. `--session-id`/`--shadow-id` optionally
/// pin the bound surface to one exact GDD identity; either requires the full
/// authority tuple.
#[derive(Debug, Args)]
pub struct ServeArgs {
    /// Pinned artifact id (e.g. `github.com/me/foo`). Part of the required
    /// authority tuple — all-or-none with `--branch`/`--version-pin`.
    #[arg(long)]
    pub artifact_id: Option<String>,
    /// Pinned branch. Part of the required authority tuple.
    #[arg(long)]
    pub branch: Option<String>,
    /// Version pin: `@LATEST` | `snapshot:<i64>` | `release:<x.y.z>` |
    /// `git_hash:<hash>`. Part of the required authority tuple; `@LATEST`
    /// resolves to a concrete snapshot at bind time.
    #[arg(long)]
    pub version_pin: Option<VersionPin>,
    /// Optional fixed version window for diff reads: `<lower>..<upper>` (either
    /// side omissible). Only meaningful alongside the full required tuple.
    #[arg(long)]
    pub version_range: Option<VersionRange>,
    /// Fixed GDD edit-session id. Requires the full authority tuple. Blank or
    /// whitespace-only values are absent and cannot satisfy the write-identity
    /// gate.
    #[arg(long)]
    pub session_id: Option<String>,
    /// Fixed shadow-workspace id. Requires the full authority tuple. May be
    /// supplied with `--session-id`; the pair is one full-equality identity.
    #[arg(long)]
    pub shadow_id: Option<String>,
    /// Kanban card key the served agent works on. Pinned together with
    /// `--agent-id`; every card-tool call must name exactly this card.
    #[arg(long)]
    pub card_id: Option<String>,
    /// Author every card-tool write is recorded as. Pinned together with
    /// `--card-id`.
    #[arg(long)]
    pub agent_id: Option<String>,
    /// Prompt profile every `hylla_enrichment_context` answer carries the body
    /// of (DL-253). Pinned here rather than asked of the agent: a summarizing
    /// agent names no profile, so this is what makes an edited template reach
    /// the run. Omitted serves no prompt at all — never a guessed profile.
    #[arg(long)]
    pub prompt_profile: Option<String>,
    /// Watch this author's questions and push answers to the Claude Code session.
    #[arg(long)]
    pub board_channel: Option<String>,
}

/// Converts the two loose CLI identity axes into the exact domain identity.
///
/// A supplied blank axis is semantically absent, matching
/// [`ShadowSessionIdentity::is_hollow`]. The fact that an identity flag was
/// supplied is preserved by returning `Some` even when BOTH values normalize
/// to `None`: `AuthorityBinding::from_optional_parts` can then enforce that the
/// full artifact tuple accompanies it, and [`build_server`] rejects the hollow
/// result before touching storage.
fn requested_identity(args: &ServeArgs) -> Option<ShadowSessionIdentity> {
    if args.session_id.is_none() && args.shadow_id.is_none() {
        return None;
    }
    let non_blank = |value: &Option<String>| {
        value
            .as_ref()
            .filter(|value| !value.trim().is_empty())
            .cloned()
    };
    Some(ShadowSessionIdentity {
        session_id: non_blank(&args.session_id),
        shadow_id: non_blank(&args.shadow_id),
    })
}

/// Every tool that refuses while this serve cannot embed, in the words an
/// operator reads them.
const EMBEDDING_TOOLS: &str = "hylla_ingest with mode embeddings, hylla_submit_summary, \
     hylla_search and hylla_query by vector, hylla_submit_concepts, \
     hylla_concept_refine split and repoint";

/// Logs, at error level, one line per store whose open-time embedding sweep
/// left rows open or failed, naming every row or the error. The store opened
/// anyway; a write that closes such a row's node refuses until it is repaired.
/// One log line and no `eprintln!`: the serve's only log sink is stderr
/// ([`crate::host`]), so a print would show the same text twice.
fn log_embedding_sweep_warnings(
    stores: &[(&str, Option<hylla_storage_sqlite::EmbeddingSweepWarning>)],
) {
    for (store, warning) in stores {
        if let Some(warning) = warning {
            tracing::error!(
                store = %store,
                rows = warning.refused.len(),
                "hylla serve: {store}: {warning}"
            );
        }
    }
}

/// The startup notice: what is off and why, one short line each. Empty when
/// every embedding this serve may be asked for resolves.
///
/// `unreadable` is each settings.db row left out, row key to reason; `content`
/// is why corpus embeddings cannot run; `board` is the board model the setting
/// names, with why it cannot run.
fn embedding_notice(
    unreadable: &BTreeMap<String, String>,
    content: Option<&hylla_ingest::ContentRuntimeError>,
    board: Option<(&str, Option<&hylla_ingest::ContentRuntimeError>)>,
) -> Vec<String> {
    let mut lines: Vec<String> = unreadable
        .iter()
        .map(|(key, reason)| {
            format!(
                "hylla serve: settings.db row `{key}` is left out, as it cannot be read: {reason}"
            )
        })
        .collect();
    if let Some(cause) = content {
        lines.push(format!(
            "hylla serve: embeddings are off: {}",
            cause.explain()
        ));
        lines.push(
            "hylla serve: the board, cards, comments, questions and keyword search work."
                .to_owned(),
        );
        lines.push(format!(
            "hylla serve: these refuse until it is fixed: {EMBEDDING_TOOLS}."
        ));
    }
    if let Some((algo, Some(cause))) = board {
        lines.push(format!(
            "hylla serve: board vector and mixed search are off (board.search names models.{algo}): {}",
            cause.explain()
        ));
    }
    lines
}

/// Refuses a snapshot pin that sees no node of an artifact that holds nodes: every read and the
/// whole ready feed would answer empty, which a caller cannot tell from finished work. Names the
/// pin and the artifact's latest ingest. An artifact holding no node at all is left to serve.
async fn refuse_a_pin_that_sees_nothing(
    storage: &hylla_storage_sqlite::SqliteStorage,
    binding: &AuthorityBinding,
) -> anyhow::Result<()> {
    use hylla_model::{NodeQuery, Scope, SnapshotPredicate};
    use hylla_storage::Storage;
    let VersionPin::Snapshot(pin) = binding.version_pin else {
        return Ok(());
    };
    let query = |snapshot| NodeQuery {
        scope: Some(Scope::Artifact(binding.artifact.clone())),
        snapshot,
        ..NodeQuery::default()
    };
    let one = std::num::NonZeroU32::MIN;
    let seen = Storage::nodes_page(storage, query(Some(SnapshotPredicate::at(pin))), one, None)
        .await
        .context("read the pinned snapshot's nodes")?;
    if !seen.items.is_empty() {
        return Ok(());
    }
    let head = Storage::nodes_page(storage, query(None), one, None)
        .await
        .context("read the artifact's current nodes")?;
    if head.items.is_empty() {
        return Ok(());
    }
    let latest = match Storage::get_artifact(storage, &binding.artifact).await {
        Ok(meta) => format!(
            "its latest ingest is snapshot:{}",
            meta.latest_version.value()
        ),
        Err(hylla_storage::StorageError::ArtifactNotFound(_)) => {
            "it records no latest ingest; pin @LATEST".to_owned()
        }
        Err(err) => return Err(err).context("read the artifact's latest ingest"),
    };
    anyhow::bail!(
        "--version-pin snapshot:{} sees no node of {}, which holds nodes; {latest}",
        pin.value(),
        binding.artifact
    )
}

/// Serves the Hylla MCP surface over stdio until the client disconnects
/// (stdin EOF).
///
/// Builds the [`ScopeBinding`] FIRST — an invalid/partial authority tuple is a
/// typed failure raised BEFORE storage or the server is touched (AC5), so a
/// misconfigured lagom spawn never opens a db or serves a byte. With no tuple
/// the binding is unrestricted (manual full-surface serving); per-kind/language/
/// tool narrowing remains a later `.mcp.json`/lagom concern.
pub async fn run(env: &common::HostEnv, args: &ServeArgs) -> anyhow::Result<()> {
    let server = build_server(env, args).await?;
    tracing::info!("hylla: serving MCP over stdio");
    // This process owns the graph. Library transports can share it and must not stop it on EOF.
    let owner = server.clone();
    let served = hylla_mcp::serve_stdio(server)
        .await
        .context("serve MCP over stdio");
    let stopped = owner
        .stop_board_write_embeddings()
        .await
        .context("stop board embeddings after stdio disconnected");
    if let Err(error) = &stopped {
        tracing::error!(%error, "board embedding shutdown failed");
    }
    served?;
    stopped?;
    tracing::info!("hylla: stdio client disconnected, server stopped");
    Ok(())
}

/// Builds the fully-wired, crash-recovered [`HyllaServer`] `run` serves — the
/// testable seam (`run` adds only the blocking stdio transport on top, which a
/// unit test cannot exercise without a live client). EVERY fallible resolution
/// runs HERE, before a byte is served: the authority tuple, storage, WAL home,
/// weights, the real settings.db (wired to BOTH the trust store and the
/// orch-only settings-admin family), the git commit identity, and the
/// `audit.db` the `hylla_audit_query_*` tools read — so any misconfiguration
/// (partial authority, out-of-domain weight, partial/empty identity,
/// unrecoverable WAL, unopenable audit store) fails LOUD at construction,
/// never mid-serve.
///
/// The embedding declaration is the exception: its resolution is held, said
/// on stderr at startup, and raised by each tool that needs it, so the board
/// serves whatever that declaration's state — part-declared, malformed, or a
/// `models.*`/`providers.*` row in settings.db that cannot be read, which is
/// left out and named.
async fn build_server(env: &common::HostEnv, args: &ServeArgs) -> anyhow::Result<HyllaServer> {
    let authority = AuthorityBinding::from_optional_parts(
        args.artifact_id.clone(),
        args.branch.clone(),
        args.version_pin.clone(),
        args.version_range.clone(),
        requested_identity(args),
    )
    .context("bind the per-spawn authority tuple")?;
    if authority
        .as_ref()
        .and_then(|binding| binding.identity.as_ref())
        .is_some_and(ShadowSessionIdentity::is_hollow)
    {
        return Err(McpError::WriteIdentityRequired.into());
    }
    let pinned = authority.clone();
    let scope = ScopeBinding::unrestricted().with_authority(authority);
    let card_pin = CardPin::from_optional_parts(args.card_id.clone(), args.agent_id.clone())
        .context("bind the per-spawn card pin")?;
    if let Some(author) = &args.board_channel {
        hylla_config::validate_board_channel_author(author).context("bind --board-channel")?;
    }
    hylla_config::refuse_retired_board_channel_keys(&common::build_cascade(env)?)
        .context("check for board-channel keys serve no longer reads")?;

    // ONE cascade for BOTH the corpus width and the embedding declaration
    // resolved against it: a second cascade could answer differently after a
    // mid-run env edit and mint a runtime whose width the open index rejects.
    let common::ServeCorpus {
        storage,
        cascade,
        width,
        unreadable,
    } = common::open_corpus_for_serve(env).await?;
    // Every location below comes off the same declarations the corpus opened
    // under, so a `storage` row cannot split one serve across two roots.
    let dirs = hylla_config::resolve_data_dirs(&cascade, None)
        .context("resolve hylla data directories")?;
    if let Some(binding) = &pinned {
        refuse_a_pin_that_sees_nothing(&storage, binding).await?;
    }
    let unreadable: BTreeMap<String, String> = unreadable
        .iter()
        .map(|row| (row.key.clone(), row.reason()))
        .collect();
    // Held, never raised: the board and every tool that needs no embedding
    // serve whatever the declaration's state, and each tool that does refuses
    // with this typed reason when it is called. A vector-less corpus
    // has nowhere for an embedding to land, so it holds that reason too.
    let content_embedding = width
        .and_then(|corpus_dim| {
            hylla_ingest::resolve_content_embedding_runtime(&cascade, &corpus_dim)
        })
        .map_err(|why| why.naming_unreadable(&unreadable));
    // The durable, config-resolved WAL root. Every serve on this data dir
    // shares it, so this one claims its own locked directory under it and
    // recovery replays only the logs of serves that are gone (SPEC §6.7.6, G2).
    let wal_root = common::resolve_gdd_wal_dir(&cascade)?;
    // Resolve the weighted-graph rerank tuning (INV-117) through the ONE
    // config cascade and inject it — WITHOUT this the served rank silently
    // falls back to `HyllaServer`'s compiled-in defaults and the operator's
    // `weights` row is dead. Fail-loud here (before serving a byte) on any
    // out-of-domain/missing/non-numeric value per weights.rs validation.
    let weights = common::resolve_weights(&cascade)?;
    // Exact unless declared. Resolved from the cascade the corpus was opened
    // under, so the served mode and the index the open converged to are one
    // declaration.
    let vector_search = hylla_config::resolve_vector_search(&cascade)
        .context("resolve the search.vector declaration")?;
    // The ONE production settings.db handle, opened ONCE and wired to BOTH
    // surfaces it feeds (below): the trust store (DL-1/DL-10/DL-12) every
    // GDD/edit leg consults before touching disk, AND the orch-only
    // `hylla_settings_model_*` admin family (EM4B/DL-89). Two independently
    // opened handles onto the same file would drift under WAL and waste an fd,
    // so `with_trust` gets a `TrustGate` over a CLONE (SettingsDb is Clone —
    // shared connection) and `with_settings` gets the original.
    let settings = common::open_settings_db(env).await?;
    // A fresh install gets our default process as editable rows. The seed never reverts a user's
    // edit, and never resurrects a composite they deleted.
    hylla_workflow::seed_shipped_defaults(&settings)
        .await
        .context("seed the shipped default workflow definitions and prompts")?;
    // A shipped workflow run over MCP needs its harness profiles and agent routes, and serve may be
    // the first host to open this settings.db. The warnings reach stderr, never the MCP stdout.
    let routes = settings
        .seed_default_agent_routes()
        .await
        .context("seed the shipped default harness profiles and agent routes")?;
    for row in &routes.edited_kept {
        tracing::warn!("{}", hylla_settings::kept_edit_warning(row));
    }
    // Insert-if-absent: the ready tool's claims refuse without a declared lease,
    // and a user's edit or removal survives.
    settings
        .seed_default_enrichment_claim_policy()
        .await
        .context("seed the shipped enrichment claim policy")?;
    // A question push reads the developer's phone choice, which the desktop
    // app also seeds; either one may open this settings.db first.
    settings
        .seed_default_notices()
        .await
        .context("seed the shipped notice choices")?;
    // Unit rules were seeded by `open_settings_db`; eligibility and the tier-2
    // pairing scopes read whatever rows the user holds, edits included.
    let unit_rules = settings
        .unit_rules_all()
        .await
        .context("load the declared per-language unit rules")?;
    let pairing_units =
        hylla_checks::DeclaredUnits::new(unit_rules.clone(), hylla_ingest::router::node_language)
            .context("hold one unit-rule declaration per language for pairing scopes")?;
    // Absent row: surface kinds stay undeclared and the frontier names them.
    let kind_rules = match settings
        .enrichment_kind_rules()
        .await
        .context("load the declared enrichment kind rules")?
    {
        Some(rules) => rules.declared()?,
        None => Default::default(),
    };
    let eligibility = hylla_enrich::DeclaredEligibilityPolicy::new(
        unit_rules,
        hylla_ingest::router::node_language,
    )
    .context("hold one unit-rule declaration per language")?
    .with_kind_rules(kind_rules)
    .context("hold the declared enrichment kind rules")?;
    // The config-resolved git commit identity (`gdd.commit_name`/`_email`).
    // `None` = unset: skip injection so boot never blocks non-GDD usage — the
    // GDD-commit leg ALONE then fail-loud rejects (`CommitIdentityUnset`) at call
    // time rather than reading the ambient gitconfig (HYLLA.md §14.1). A
    // partial/empty identity already failed LOUD inside `resolve_commit_identity`
    // (before serving a byte), never a silent half-signature.
    let commit_identity = common::resolve_commit_identity(&cascade)?;
    let audit = open_audit_db(&dirs, &cascade).await?;
    // Every item an agent writes through this serve stores its writer's id.
    let work = open_work_graph(&dirs, &cascade)
        .await?
        .with_author_ids(settings.clone())
        .await?
        .with_board_write_embeddings(settings.clone(), cascade.clone())?;
    // A corrupt embedding row does not stop either store opening: it is
    // logged here once per start, on stderr, and refused by the write that
    // closes its node.
    log_embedding_sweep_warnings(&[
        ("hylla.db", storage.embedding_sweep_warning()),
        ("work.db", work.embedding_sweep_warning()),
    ]);
    // A request the person decided whose answer is not on the board yet (a
    // process stopped between the two writes, or work.db was held) is
    // finished before any agent reads the board, so the agent that asked is
    // answered. It is tried once: a failure is logged and never stops the
    // serve, because every board read shows the decision from settings.db.
    match hylla_work::settings_request::finish_decided(
        &work,
        &settings,
        &hylla_work::Author::new(hylla_work::DEVELOPER)
            .context("the person's name as the board writes it")?,
    )
    .await
    {
        Ok(finished) => {
            if let Some(reason) = finished.queue_push_failed {
                tracing::error!(
                    %reason,
                    "a settings decision's answer landed but what it released was not pushed; \
                     each agent it held is handed its work by its next event"
                );
            }
        }
        Err(e) => tracing::warn!(
            error = %e,
            "a settings decision is recorded but its card's row could not be updated yet; \
             board reads show the decision"
        ),
    }
    // Meaning search an approval turned on whose index the deciding host
    // never made (it stopped first): made once here, so a meaning search is
    // not left saying it is getting ready. A failure is logged and kept, so a
    // meaning search on this serve says it could not get ready and why; a
    // held lock is another writer at work, which may make it. Keyword search
    // works either way.
    let board_index_failed =
        match hylla_work::ready_declared_board_search(&work, &settings, Some(&cascade)).await {
            Ok(_) => None,
            Err(e) => {
                tracing::warn!(
                    error = %e,
                    "meaning search is on but the board's vector index could not be made yet"
                );
                let held = matches!(&e, hylla_work::BoardSearchRefusal::Work(inner)
                    if inner.is_lock_contention());
                (!held).then_some(e)
            }
        };
    let work_limits =
        hylla_work::WorkLimits::resolve(&cascade).context("resolve the work.limits declaration")?;
    // The desktop's terminals: the service on this data root, under the reply
    // bound the desktop declared for it. Undeclared, the terminal tools refuse
    // by name.
    let terminal_bounds = settings
        .terminal_sessions()
        .await
        .context("read the terminal_sessions bounds")?;
    let board_channel = board_channel(&cascade, card_pin.as_ref(), args.board_channel.as_deref())?;
    // A session is addressable from the moment it starts, not only after it
    // first writes (DL-619): the server records its name when the client
    // asks to start. A card-pinned agent is reached on its own card, through
    // its writes there, and is no session to pick.
    let board_channel = match board_channel {
        Some(channel) if channel.card().is_none() => {
            let bound = hylla_mcp::board_channel::board_name(&settings, channel.author())
                .await
                .context("read this session's board name from settings.db")?;
            if let Some(alias) = &bound.alias {
                eprintln!(
                    "hylla serve: --board-channel {alias} is an older name of {name}; this session is addressed as {name}",
                    name = bound.author.as_str()
                );
            }
            // One live session per name: a second serve is refused here, by
            // the name its alias means, never left to take the first's
            // items over.
            let claim = hylla_settings::claim_board_name(
                dirs.board_sessions().path.as_std_path(),
                bound.author.as_str(),
            )?;
            Some(channel.speaking_as(bound.author).holding(claim))
        }
        other => other,
    };
    // Resolved before serving so a broken sink declaration refuses startup
    // rather than surfacing on the first question.
    let notify =
        hylla_config::resolve_notify_config(&cascade).context("resolve the notify declaration")?;
    if notify.declares_ntfy() {
        tracing::warn!("{}", hylla_config::NTFY_DEPRECATED_WARNING);
    }
    // Seeded from this root's flavor when `settings` was opened, so the link
    // opens the phone app paired with this root, never the binary's build.
    let question_link = settings
        .question_link()
        .await
        .context("read the question link")?;
    // Board embeddings resolve their model off the same declarations. The
    // on/off setting is read per call; a model row declared after this serve
    // started is not in these declarations until it restarts.
    let board_cascade = cascade.clone();
    // Said once, before the first byte is served, so the operator learns what
    // is off and which declaration fixes it without calling a tool first.
    // A row that cannot be read is not this report's to refuse on: board
    // search names it on its own call.
    let board_model = match settings.board_search().await {
        Ok(setting) => setting.and_then(|setting| setting.embedding_algo().map(str::to_owned)),
        Err(e) => {
            eprintln!("hylla serve: the board.search setting could not be read: {e}");
            None
        }
    };
    let board_embedding = board_model.map(|algo| {
        let refused = hylla_work::BoardEmbedder::resolve(&cascade, &algo)
            .err()
            .map(|why| why.naming_unreadable(&unreadable));
        (algo, refused)
    });
    for line in embedding_notice(
        &unreadable,
        content_embedding.as_ref().err(),
        board_embedding
            .as_ref()
            .map(|(algo, refused)| (algo.as_str(), refused.as_ref())),
    ) {
        eprintln!("{line}");
    }
    // Bounds resolve per run off this cascade, so a serve that never drives a workflow is not
    // refused for a declaration only a run needs.
    let workflow_host = hylla_runtime::run::DeclaredRunHost::new(
        settings.clone(),
        audit.clone(),
        dirs.clone(),
        cascade,
        hylla_work::Author::new(PROJECTION_AUTHOR).context("name the projection's author")?,
        common::own_gate()?,
    );
    let server =
        HyllaServer::claiming_gdd_wal(scope, Arc::new(storage), &wal_root, content_embedding)
            .with_context(|| format!("claim this serve's GDD write-ahead log under {wal_root}"))?;
    let server = server
        .with_weights(weights)
        .with_vector_search(vector_search.mode)
        .with_eligibility(eligibility)
        .with_pairing_units(pairing_units)
        .with_audit(audit)
        .with_work(work)
        .with_work_limits(work_limits)
        .with_board_cascade(board_cascade)
        .with_unreadable_declarations(unreadable)
        .with_notify(notify)
        .with_question_link(question_link)
        .with_workflow_control(RuntimeWorkflowControl(workflow_host))
        .with_trust(TrustGate::new(settings.clone()))
        // Servers are rooted at a copy under this host's resolved data dir,
        // never at the repository: a server writes into the tree it is rooted
        // at, and ingest must leave the checkout exactly as it found it.
        .with_lsp_workspace_root(dirs.lsp_workspaces().path)
        // The blob root `hylla ingest` writes, so an MCP ingest naming none
        // lands its blobs under the data dir, never under this process's cwd.
        .with_blob_root(dirs.blobs.path.clone())
        // Wire the orch-only settings-admin family (EM4B/DL-89) so the
        // `hylla_settings_model_*` tools this surface ADVERTISES actually reach
        // a real store rather than fail-loud `SettingsNotConfigured`. Only an
        // UNBOUND (orchestrator) serve passes `enforce_orch_only`; a lagom-bound
        // spawn is structurally refused regardless, so wiring it unconditionally
        // is safe.
        .with_settings(settings);
    let server = match commit_identity {
        Some(identity) => server.with_commit_identity(identity),
        None => server,
    };
    let server = match &board_index_failed {
        Some(refusal) => server.with_board_index_failure(refusal),
        None => server,
    };
    // An agent's harness starts this server in the project it works in, so
    // that is the project its attachments are copied into.
    let server = match std::env::current_dir() {
        Ok(dir) => server.with_working_dir(dir),
        Err(e) => {
            tracing::warn!(error = %e, "the working folder is unreadable; attachments go to the desktop's open project");
            server
        }
    };
    let server = match terminal_bounds {
        Some(bounds) => server.with_terminal_sessions(
            dirs.terminal_sessions_socket().path,
            std::time::Duration::from_millis(bounds.connect_timeout_ms.get()),
            std::time::Duration::from_millis(bounds.close_grace_ms.get()),
        ),
        None => server,
    };
    // Inherited from the desktop terminal the agent that started this serve
    // runs in; every question raised here names it.
    let server = match hylla_config::terminal_identity()
        .context("read the desktop terminal this serve runs in")?
    {
        Some(terminal) => server.with_terminal_identity(terminal),
        None => server,
    };
    let server = match card_pin {
        Some(pin) => server.with_card_pin(pin),
        None => server,
    };
    let server = server.with_board_sessions_dir(dirs.board_sessions().path.into_std_path_buf());
    let server = match board_channel {
        Some(channel) => server.with_board_channel(channel),
        None => server,
    };
    let server = match &args.prompt_profile {
        Some(declared) => server.with_prompt_profile(
            hylla_settings::ProfileName::parse(declared)
                .context("bind the per-spawn prompt profile")?,
        ),
        None => server,
    };
    // Startup crash-recovery: converge any edit-session intent a prior
    // process left dangling BEFORE serving (SPEC §6.7.6 step 5). Fail loud —
    // a WAL that cannot be recovered must not be silently served over.
    //
    // `recover_gdd` converges the WAL edit INTENT only; the working GRAPH rows a
    // crashed session left in the corpus db survive untouched. The SESSION half
    // of crash-recovery is lazy + first-write-gated, NOT a boot sweep: this fresh
    // process's `gdd_adopted_bands` starts EMPTY, so the first GDD edit against a
    // stranded band is refused (`StaleWorkingBand` → resume|abandon) rather than
    // silently continued (HYLLA.md universal crash-recovery).
    let recovery = server
        .recover_gdd()
        .context("recover GDD edit-session WAL on startup")?;
    // stdout carries the MCP protocol, so a kept log is shown on stderr, once per start.
    for kept in &recovery.kept {
        eprintln!("hylla serve: {kept}");
    }
    Ok(server)
}

/// Whose questions the board channel watches: the `--board-channel` author,
/// on that author's card when the serve is pinned. A pin naming a different
/// agent refuses to start rather than watch someone it was not told to.
fn board_channel(
    cascade: &hylla_config::Cascade,
    pin: Option<&CardPin>,
    flag: Option<&str>,
) -> anyhow::Result<Option<hylla_mcp::board_channel::BoardChannel>> {
    let Some(author) = flag else {
        return Ok(None);
    };
    let (author, card) = match pin {
        Some(pin) if author != pin.agent_id() => anyhow::bail!(
            "--board-channel {author:?} contradicts this serve's pinned agent {:?}; \
             a pinned serve watches its own questions",
            pin.agent_id()
        ),
        Some(pin) => (author.to_owned(), Some(pin.card_id().to_owned())),
        None => (author.to_owned(), None),
    };
    let poll_interval =
        hylla_config::resolve_board_channel_interval(cascade).with_context(|| {
            format!(
                "--board-channel needs the `{row}` row: run `hylla settings set {row} \
             '{{\"poll_interval_ms\":2000}}'`",
                row = hylla_config::BOARD_CHANNEL_ROW
            )
        })?;
    Ok(Some(hylla_mcp::board_channel::BoardChannel::new(
        poll_interval,
        hylla_work::Author::named(author).context("name the board channel's author")?,
        card,
    )))
}

/// Opens the `audit.db` read handle the `hylla_audit_query_*` tools resolve
/// through, at the path [`hylla_config::DataDirs::audit_db`] puts under the data
/// root — the THIRD db, deliberately outside any `storage.db_path` override.
///
/// FAIL-LOUD, never a silent `audit: None`: an unopenable audit store aborts the
/// serve carrying the real driver error, because a server that quietly kept the
/// unwired handle would answer `AuditNotConfigured` to an operator who believes
/// auditing is on — strictly worse than refusing to start.
///
/// Creates the parent directory for the same reason a first serve creates
/// `settings.db`: a fresh machine has no data root yet, and demanding the
/// operator `mkdir` one is a failure with no cause.
async fn open_audit_db(
    dirs: &hylla_config::DataDirs,
    cascade: &hylla_config::Cascade,
) -> anyhow::Result<hylla_audit::AuditDb> {
    let path = dirs.audit_db().path;
    if let Some(parent) = path.parent()
        && !parent.as_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("create parent directory for audit db {path}"))?;
    }
    common::open_audit_at(cascade, &path).await
}

/// Opens `work.db` at the path [`hylla_config::DataDirs::work_db`] resolves,
/// under the write-contention policy `cascade` declares.
///
/// Fail-loud like the audit store: a serve that quietly dropped the work graph
/// would answer every card call "not configured" to an agent pinned to a card.
async fn open_work_graph(
    dirs: &hylla_config::DataDirs,
    cascade: &hylla_config::Cascade,
) -> anyhow::Result<WorkGraph> {
    let path = dirs.work_db().path;
    if let Some(parent) = path.parent()
        && !parent.as_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("create parent directory for work db {path}"))?;
    }
    hylla_work::WorkGraph::open(dirs, cascade)
        .await
        .with_context(|| format!("open work db at {path}"))
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    #[derive(Debug, Parser)]
    struct ServeParser {
        #[command(flatten)]
        args: ServeArgs,
    }

    fn channel_cascade() -> hylla_config::Cascade {
        let mut cascade = hylla_config::Cascade::new();
        cascade.push(
            hylla_config::Layer::defaults("[board.channel]\npoll_interval_ms = 10\n")
                .expect("valid toml"),
        );
        cascade
    }

    fn pin(agent: &str) -> CardPin {
        CardPin::from_optional_parts(Some("card-1".into()), Some(agent.into()))
            .expect("pin")
            .expect("pinned")
    }

    /// The real serve build over a data dir whose `work.db` holds an embedding
    /// row with corrupt history: the server still builds, and the row is
    /// logged once, at ERROR, naming `work.db` and the row. The corpus has no
    /// warning and says nothing. Captured off a real subscriber; the serve's
    /// own sink is stderr ([`crate::host`]).
    #[tokio::test]
    async fn a_corrupt_work_db_embedding_row_is_logged_once_at_error_by_the_serve() {
        use std::sync::{Arc, Mutex};

        const ARTIFACT: &str = "github.com/hylla-io/serve-corrupt-vector";
        const NODE: &str = "github.com/hylla-io/serve-corrupt-vector@main/broken";

        #[derive(Clone)]
        struct CaptureWriter(Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for CaptureWriter {
            fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
                self.0
                    .lock()
                    .expect("capture buffer")
                    .extend_from_slice(data);
                Ok(data.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for CaptureWriter {
            type Writer = Self;
            fn make_writer(&'a self) -> Self::Writer {
                self.clone()
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let config = serve_root(dir.path(), ":memory:", serde_json::json!({}), false).await;
        // The same resolution build_server opens work.db through.
        let path = hylla_config::resolve_data_dirs(
            &common::build_cascade(&config).expect("cascade"),
            None,
        )
        .expect("data dirs")
        .work_db()
        .path;

        // A work.db with a vector table, made the way a host makes one.
        let seed = hylla_storage_sqlite::SqliteStorage::open_local(path.as_std_path())
            .await
            .expect("open the seed store");
        seed.configure_embedding_dim(std::num::NonZeroU32::new(8).expect("non-zero"))
            .expect("configure the width");
        seed.ensure_schema().await.expect("schema");
        drop(seed);
        // A node window closed at a NEGATIVE snapshot, which no write path
        // mints, with its vector still open inside it. In an artifact of its
        // own, so no board projection reads it.
        let start = hylla_model::Snapshot::committed(1).expect("c1").value();
        {
            let conn = rusqlite::Connection::open(path.as_std_path()).expect("plain connection");
            conn.execute(
                "INSERT INTO nodes
                    (scope_kind, artifact_id, branch, node_id, kind, name, version_start, version_end)
                 VALUES ('artifact', ?1, 'main', ?2, 'fn', 'broken', ?3, NULL)",
                rusqlite::params![ARTIFACT, NODE, start],
            )
            .expect("the node");
            conn.execute(
                "UPDATE nodes SET version_end = -1
                 WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = 'main'
                   AND node_id = ?2",
                rusqlite::params![ARTIFACT, NODE],
            )
            .expect("the corrupt close");
            conn.execute(
                "INSERT INTO node_embeddings
                    (scope_kind, artifact_id, branch, node_id, facet, embedding,
                     version_start, version_end)
                 VALUES ('artifact', ?1, 'main', ?2, 'content', zeroblob(32), ?3, NULL)",
                rusqlite::params![ARTIFACT, NODE, start],
            )
            .expect("its open vector");
        }

        let buf = Arc::new(Mutex::new(Vec::<u8>::new()));
        let subscriber = tracing_subscriber::fmt()
            .with_writer(CaptureWriter(Arc::clone(&buf)))
            .with_ansi(false)
            .finish();
        // Thread-local, and a tokio test runs on this one thread, so every
        // record build_server itself emits is captured.
        let guard = tracing::subscriber::set_default(subscriber);
        build_server(&config, &unrestricted_args())
            .await
            .unwrap_or_else(|e| panic!("a corrupt work.db row must not stop the serve: {e:#}"));
        drop(guard);

        let out = String::from_utf8(buf.lock().expect("capture buffer").clone()).expect("utf8");
        let shown: Vec<&str> = out.lines().filter(|line| line.contains(NODE)).collect();
        assert_eq!(shown.len(), 1, "the row is shown exactly once: {out}");
        assert!(
            shown[0].contains("ERROR")
                && shown[0].contains("hylla serve: work.db: ")
                && shown[0].contains("corrupt close -1"),
            "an error-level line naming the store, the row and why: {}",
            shown[0]
        );
        assert!(
            !out.contains("hylla serve: hylla.db: "),
            "the corpus opened clean and says nothing: {out}"
        );
    }

    #[test]
    fn a_pinned_serve_watches_its_card_and_refuses_a_contradicting_author() {
        let channel = board_channel(&channel_cascade(), Some(&pin("builder")), Some("builder"))
            .expect("resolves")
            .expect("on");
        assert!(
            format!("{channel:?}").contains("\"builder\""),
            "{channel:?}"
        );
        assert!(format!("{channel:?}").contains("\"card-1\""), "{channel:?}");
        let err = board_channel(
            &channel_cascade(),
            Some(&pin("builder")),
            Some("orchestrator"),
        )
        .expect_err("a contradicting author refuses");
        assert!(err.to_string().contains("contradicts"), "{err}");
    }

    /// What an agent reads of a run that hit an error and went unaudited, written out so a change
    /// to the words fails here.
    const UNAUDITED_READS: &str =
        "the workflow run hit an error and went unaudited; the server log has the detail";

    /// Both unaudited ends reach an MCP caller as `Unaudited`, never as a plain failure it could
    /// retry, and each hands back its run: one that finished with its disposition, and one that
    /// ended in error with its id and the fixed words.
    #[test]
    fn an_unaudited_run_is_refused_as_unaudited_over_mcp() {
        use hylla_runtime::RuntimeError;
        use hylla_runtime::run::DeclaredRunError;
        use hylla_runtime::run_audit::RunAuditError;
        const RUN: &str = "wf-run-unaudited-mcp";
        let overflow = || RunAuditError::ByteOverflow {
            workflow_run_id: RUN.to_owned(),
        };

        let finished = RuntimeWorkflowControl::refusal(DeclaredRunError::Unaudited {
            report: Box::new(hylla_workflow::RunReport {
                run_id: RUN.to_owned(),
                status: hylla_workflow::RunStatus::Completed,
                output: serde_json::json!({}),
                content_hash: "0123456789abcdef".to_owned(),
                error: None,
                suspended: None,
            }),
            source: overflow(),
        });
        assert_eq!(finished.refusal, WorkflowRefusal::Unaudited);
        let run = finished
            .run
            .expect("the finished run's disposition is handed back");
        assert_eq!(
            (run.run_id.as_str(), run.status.as_str()),
            (RUN, "completed")
        );

        let errored = RuntimeWorkflowControl::refusal(DeclaredRunError::FailedUnaudited {
            run_id: RUN.to_owned(),
            report: None,
            drive: Box::new(RuntimeError::Engine(
                hylla_workflow::EngineError::EmptyRunField { field: "branch" },
            )),
            source: Box::new(overflow()),
        });
        assert_eq!(errored.refusal, WorkflowRefusal::Unaudited);
        assert_eq!(errored.message, UNAUDITED_READS);
        let run = errored.run.expect("the run stays named in the data");
        assert_eq!(run.run_id, RUN);
        assert_eq!(run.status, "failed");

        let unprojected = RuntimeWorkflowControl::refusal(DeclaredRunError::FailedUnaudited {
            run_id: RUN.to_owned(),
            report: Some(Box::new(hylla_workflow::RunReport {
                run_id: RUN.to_owned(),
                status: hylla_workflow::RunStatus::Completed,
                output: serde_json::json!({}),
                content_hash: "0123456789abcdef".to_owned(),
                error: None,
                suspended: None,
            })),
            drive: Box::new(RuntimeError::Engine(
                hylla_workflow::EngineError::EmptyRunField { field: "branch" },
            )),
            source: Box::new(overflow()),
        });
        assert_eq!(unprojected.refusal, WorkflowRefusal::Unaudited);
        let run = unprojected
            .run
            .expect("a run whose projection and audit both failed is handed back");
        assert_eq!(
            (run.run_id.as_str(), run.status.as_str()),
            (RUN, "completed")
        );
    }

    /// An audit error's own words can hold stored row text. An agent reads the fixed words, whole,
    /// with the run in the data, and the log holds both failures at error level. A drive that
    /// cannot say whether it started the run may have left it waiting, so its status claims no end.
    #[test]
    fn an_audit_error_holding_row_text_reads_the_fixed_words_and_stays_in_the_log() {
        use hylla_runtime::RuntimeError;
        use hylla_runtime::run::DeclaredRunError;
        use hylla_runtime::run_audit::RunAuditError;
        const RUN: &str = "wf-run-row-text";
        let (refused, lines) = refused_and_logged(DeclaredRunError::FailedUnaudited {
            run_id: RUN.to_owned(),
            report: None,
            drive: Box::new(RuntimeError::Engine(
                hylla_workflow::EngineError::EmptyRunField { field: "branch" },
            )),
            source: Box::new(RunAuditError::Audit(hylla_audit::AuditError::CorruptRow {
                run_id: Some(RUN.to_owned()),
                detail: "the-stored-row-text".to_owned(),
            })),
        });
        assert_eq!(refused.message, UNAUDITED_READS);
        assert_eq!(refused.refusal, WorkflowRefusal::Unaudited);
        let run = refused.run.expect("the run stays named in the data");
        assert_eq!(run.run_id, RUN);
        assert_eq!(run.status, "failed");
        assert!(
            lines.iter().any(|line| line.starts_with("level=ERROR ")
                && line.contains("the-stored-row-text")
                && line.contains("run field branch must be non-empty")),
            "the log must hold both failures at error level: {lines:?}"
        );

        let (unknown, _) = refused_and_logged(DeclaredRunError::FailedUnaudited {
            run_id: RUN.to_owned(),
            report: None,
            drive: Box::new(RuntimeError::Engine(
                hylla_workflow::EngineError::EmptyRunField { field: "branch" },
            )),
            source: Box::new(RunAuditError::StartUnknown {
                workflow_run_id: RUN.to_owned(),
            }),
        });
        assert_eq!(unknown.message, UNAUDITED_READS);
        assert_eq!(
            unknown.run.expect("the run stays named in the data").status,
            "unknown"
        );
    }

    /// What a test sees of the log: each event's level and fields, one line each.
    #[derive(Clone, Default)]
    struct Logged(std::sync::Arc<std::sync::Mutex<Vec<String>>>);

    struct Fields(String);

    impl tracing::field::Visit for Fields {
        fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
            self.0.push_str(&format!("{}={value:?} ", field.name()));
        }
    }

    impl tracing::Subscriber for Logged {
        fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
            true
        }
        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }
        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn event(&self, event: &tracing::Event<'_>) {
            let mut fields = Fields(format!("level={} ", event.metadata().level()));
            event.record(&mut fields);
            self.0.lock().expect("log").push(fields.0);
        }
        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}
    }

    /// The refusal `err` becomes, and every line logged while it was made.
    fn refused_and_logged(
        err: hylla_runtime::run::DeclaredRunError,
    ) -> (
        hylla_mcp::tools::workflow_run::WorkflowControlError,
        Vec<String>,
    ) {
        let logged = Logged::default();
        let refusal = {
            let _in_this_call = tracing::subscriber::set_default(logged.clone());
            RuntimeWorkflowControl::refusal(err)
        };
        let lines = logged.0.lock().expect("log").clone();
        (refusal, lines)
    }

    /// A finished run behind a failed projection keeps its id and status in the reply, so the
    /// caller does not run finished work again, and every one of them reads as the drift or the
    /// real failure it is. The report comes back from `run_declared` in
    /// `hylla-runtime/tests/developer_resume.rs`; this holds what the reply does with it.
    #[test]
    fn a_run_behind_a_failed_projection_keeps_its_id_in_the_refusal() {
        use hylla_runtime::RuntimeError;
        use hylla_runtime::run::{DeclaredRunError, UnprojectedRun};
        use hylla_runtime::work_projection::ProjectionError;
        use hylla_work::WorkError;
        const RUN: &str = "wf-run-unprojected";
        let unprojected = |work| {
            DeclaredRunError::Unprojected(Box::new(UnprojectedRun {
                report: hylla_workflow::RunReport {
                    run_id: RUN.to_owned(),
                    status: hylla_workflow::RunStatus::Completed,
                    output: serde_json::json!({}),
                    content_hash: "0123456789abcdef".to_owned(),
                    error: None,
                    suspended: None,
                },
                error: RuntimeError::from(ProjectionError::Work(work)),
            }))
        };
        let id = || {
            hylla_model::NodeIdBuilder::new(
                &hylla_model::ArtifactRef::new("github.com/me/foo", "dev").expect("artifact"),
            )
            .build()
        };
        for (lost, logs) in [
            (
                WorkError::Drift {
                    id: id(),
                    expected: "00000000-0000-0000-0000-000000000000"
                        .parse()
                        .expect("uuid"),
                    what: "another writer moved it to private-column first".to_owned(),
                },
                false,
            ),
            (
                WorkError::Storage(hylla_storage::StorageError::CasDrift {
                    id: id(),
                    cause: hylla_storage::CasDriftCause::StaleSnapshot,
                    detail: "the batch lands below the mark".to_owned(),
                }),
                true,
            ),
        ] {
            let (refusal, lines) = refused_and_logged(unprojected(lost));
            assert_eq!(refusal.message, "another writer changed it first");
            assert_eq!(
                lines.iter().any(|line| line.contains("stale-snapshot")),
                logs,
                "{lines:?}"
            );
            assert_eq!(refusal.refusal, WorkflowRefusal::Failed);
            let run = refusal.run.expect("the finished run is handed back");
            assert_eq!(
                (run.run_id.as_str(), run.status.as_str()),
                (RUN, "completed")
            );
        }

        let other = RuntimeWorkflowControl::refusal(unprojected(WorkError::EmptyTitle));
        assert_eq!(other.message, "title must not be empty");
        assert_eq!(
            other.run.expect("the finished run is handed back").run_id,
            RUN
        );
    }

    /// A raw storage refusal reads as the fixed sentence on this route too, and its real error
    /// stays in the log, whichever carrier holds it. A typed drift is healthy, so it logs nothing.
    #[test]
    fn a_raw_cas_refusal_reads_as_the_fixed_sentence_and_stays_in_the_log() {
        use hylla_runtime::RuntimeError;
        use hylla_runtime::run::DeclaredRunError;
        use hylla_runtime::run_audit::RunAuditError;
        use hylla_runtime::work_projection::ProjectionError;
        use hylla_work::WorkError;
        const RUN: &str = "wf-run-raw";
        let raw = || {
            WorkError::Storage(hylla_storage::StorageError::CasDrift {
                id: hylla_model::NodeIdBuilder::new(
                    &hylla_model::ArtifactRef::new("github.com/me/foo", "dev").expect("artifact"),
                )
                .build(),
                cause: hylla_storage::CasDriftCause::StaleSnapshot,
                detail: "the batch lands below the mark".to_owned(),
            })
        };
        let projected = |work| RuntimeError::from(ProjectionError::Work(work));
        let in_the_log = |lines: &[String]| {
            assert!(
                lines.iter().any(|line| line.starts_with("level=ERROR ")
                    && line.contains("stale-snapshot")
                    && line.contains("the batch lands below the mark")),
                "the log must hold the real error at error level: {lines:?}"
            );
        };

        let (projection, lines) = refused_and_logged(projected(raw()).into());
        assert_eq!(projection.message, "another writer changed it first");
        assert_eq!(projection.refusal, WorkflowRefusal::Failed);
        in_the_log(&lines);

        let (carried, lines) = refused_and_logged(DeclaredRunError::Work(raw()));
        assert_eq!(carried.message, "another writer changed it first");
        in_the_log(&lines);

        let (unaudited, lines) = refused_and_logged(DeclaredRunError::FailedUnaudited {
            run_id: RUN.to_owned(),
            report: None,
            drive: Box::new(projected(raw())),
            source: Box::new(RunAuditError::ByteOverflow {
                workflow_run_id: RUN.to_owned(),
            }),
        });
        assert_eq!(unaudited.message, UNAUDITED_READS);
        in_the_log(&lines);

        let (healthy, lines) = refused_and_logged(
            projected(WorkError::Drift {
                id: hylla_model::NodeIdBuilder::new(
                    &hylla_model::ArtifactRef::new("github.com/me/foo", "dev").expect("artifact"),
                )
                .build(),
                expected: "00000000-0000-0000-0000-000000000000"
                    .parse()
                    .expect("uuid"),
                what: "another writer moved it to private-column first".to_owned(),
            })
            .into(),
        );
        assert_eq!(healthy.message, "another writer changed it first");
        assert_eq!(lines, Vec::<String>::new(), "a typed drift is no fault");
    }

    /// Every storage cause but a lost race, a new one too, reads as a fault on this route: the
    /// reply is compared whole, holds no row or detail, and the real error stays in the log.
    #[test]
    fn a_storage_fault_reads_as_cannot_complete_and_stays_in_the_log() {
        use hylla_runtime::RuntimeError;
        use hylla_runtime::run::{DeclaredRunError, UnprojectedRun};
        use hylla_runtime::run_audit::RunAuditError;
        use hylla_runtime::work_projection::ProjectionError;
        use hylla_storage::CasDriftCause;
        use hylla_work::WorkError;
        const RUN: &str = "wf-run-fault";
        const READS: &str = "board data failed a check; the server log has the detail";
        let report = || hylla_workflow::RunReport {
            run_id: RUN.to_owned(),
            status: hylla_workflow::RunStatus::Completed,
            output: serde_json::json!({}),
            content_hash: "0123456789abcdef".to_owned(),
            error: None,
            suspended: None,
        };
        for cause in CasDriftCause::ALL {
            let raw = || {
                WorkError::Storage(hylla_storage::StorageError::CasDrift {
                    id: hylla_model::NodeIdBuilder::new(
                        &hylla_model::ArtifactRef::new("github.com/me/foo", "dev")
                            .expect("artifact"),
                    )
                    .build(),
                    cause,
                    detail: "the-stored-detail".to_owned(),
                })
            };
            let projected = || RuntimeError::from(ProjectionError::Work(raw()));
            let held = |lines: &[String]| {
                assert!(
                    lines.iter().any(|line| line.starts_with("level=ERROR ")
                        && line.contains(&cause.to_string())
                        && line.contains("the-stored-detail")),
                    "{cause}: the log must hold the real error at error level: {lines:?}"
                );
            };
            if matches!(
                cause,
                CasDriftCause::AnchorDrift
                    | CasDriftCause::TargetAbsent
                    | CasDriftCause::StaleSnapshot
            ) {
                let (race, lines) = refused_and_logged(projected().into());
                assert_eq!(race.message, "another writer changed it first", "{cause}");
                assert_eq!(race.refusal, WorkflowRefusal::Failed, "{cause}");
                held(&lines);
                continue;
            }

            let (fault, lines) = refused_and_logged(projected().into());
            assert_eq!(fault.message, READS, "{cause}");
            assert_eq!(
                fault.refusal,
                WorkflowRefusal::ReadCannotComplete,
                "{cause}"
            );
            assert!(fault.run.is_none(), "{cause}");
            held(&lines);

            let (carried, lines) = refused_and_logged(DeclaredRunError::Work(raw()));
            assert_eq!(carried.message, READS, "{cause}");
            assert_eq!(
                carried.refusal,
                WorkflowRefusal::ReadCannotComplete,
                "{cause}"
            );
            held(&lines);

            let (finished, lines) =
                refused_and_logged(DeclaredRunError::Unprojected(Box::new(UnprojectedRun {
                    report: report(),
                    error: projected(),
                })));
            assert_eq!(finished.message, READS, "{cause}");
            assert_eq!(
                finished.refusal,
                WorkflowRefusal::ReadCannotComplete,
                "{cause}"
            );
            assert_eq!(
                finished
                    .run
                    .expect("the finished run is handed back")
                    .run_id,
                RUN,
                "{cause}"
            );
            held(&lines);

            let (unaudited, lines) = refused_and_logged(DeclaredRunError::FailedUnaudited {
                run_id: RUN.to_owned(),
                report: Some(Box::new(report())),
                drive: Box::new(projected()),
                source: Box::new(RunAuditError::ByteOverflow {
                    workflow_run_id: RUN.to_owned(),
                }),
            });
            assert_eq!(unaudited.message, UNAUDITED_READS, "{cause}");
            assert_eq!(unaudited.refusal, WorkflowRefusal::Unaudited, "{cause}");
            held(&lines);
        }
    }

    /// An agent reads the one fixed sentence for a drift on a workflow run, every other failure
    /// keeps its words, and a run that also went unaudited reads its own fixed words. Firing this
    /// for real takes two projections racing, so the errors are built by hand from the typed
    /// variants the run returns.
    #[test]
    fn a_drift_reaches_a_workflow_refusal_as_the_fixed_sentence() {
        use hylla_runtime::RuntimeError;
        use hylla_runtime::run::DeclaredRunError;
        use hylla_runtime::run_audit::RunAuditError;
        use hylla_runtime::work_projection::ProjectionError;
        use hylla_work::WorkError;
        use hylla_workflow::EngineError;
        const RUN: &str = "wf-run-drift";
        let drift = || WorkError::Drift {
            id: hylla_model::NodeIdBuilder::new(
                &hylla_model::ArtifactRef::new("github.com/me/foo", "dev").expect("artifact"),
            )
            .build(),
            expected: "00000000-0000-0000-0000-000000000000"
                .parse()
                .expect("uuid"),
            what: "another writer moved it to private-column first".to_owned(),
        };
        let projected = |work| RuntimeError::from(ProjectionError::Work(work));
        let unaudited = |drive| DeclaredRunError::FailedUnaudited {
            run_id: RUN.to_owned(),
            report: None,
            drive: Box::new(drive),
            source: Box::new(RunAuditError::ByteOverflow {
                workflow_run_id: RUN.to_owned(),
            }),
        };

        let plain = RuntimeWorkflowControl::refusal(projected(drift()).into());
        assert_eq!(plain.message, "another writer changed it first");
        assert_eq!(plain.refusal, WorkflowRefusal::Failed);

        let opening = RuntimeWorkflowControl::refusal(DeclaredRunError::Work(drift()));
        assert_eq!(opening.message, "another writer changed it first");

        let both = RuntimeWorkflowControl::refusal(unaudited(projected(drift())));
        assert_eq!(both.message, UNAUDITED_READS);
        assert_eq!(both.refusal, WorkflowRefusal::Unaudited);

        let other_work = RuntimeWorkflowControl::refusal(projected(WorkError::EmptyTitle).into());
        assert_eq!(other_work.message, "title must not be empty");

        let engine = || RuntimeError::Engine(EngineError::EmptyRunField { field: "branch" });
        let other_drive = RuntimeWorkflowControl::refusal(engine().into());
        assert_eq!(
            other_drive.message,
            "run field branch must be non-empty (ArtifactRef mandatory-non-empty)"
        );

        let other_unaudited = RuntimeWorkflowControl::refusal(unaudited(engine()));
        assert_eq!(other_unaudited.message, UNAUDITED_READS);
    }

    fn shutdown_failure() -> hylla_work::BoardWriteEmbedFailure {
        hylla_work::BoardWriteEmbedFailure::Failed {
            reason: "shutdown-join-sentinel".to_owned(),
        }
    }

    fn shutdown_report(status: hylla_workflow::RunStatus) -> hylla_workflow::RunReport {
        hylla_workflow::RunReport {
            run_id: "finished-before-shutdown".to_owned(),
            status,
            output: serde_json::json!({}),
            content_hash: "0123456789abcdef".to_owned(),
            error: Some("drive-detail-sentinel".to_owned()),
            suspended: None,
        }
    }

    #[test]
    fn a_shutdown_refusal_preserves_the_audited_run_disposition_over_mcp() {
        use hylla_runtime::run::DeclaredRunError;
        use hylla_workflow::RunStatus;
        for (status, expected) in [
            (RunStatus::Completed, "completed"),
            (RunStatus::Failed, "failed"),
            (RunStatus::Cancelled, "cancelled"),
            (RunStatus::Suspended, "suspended"),
        ] {
            let refused = RuntimeWorkflowControl::refusal(DeclaredRunError::ReportShutdown {
                report: Box::new(shutdown_report(status)),
                shutdown: shutdown_failure(),
            });
            assert_eq!(refused.refusal, WorkflowRefusal::Failed);
            assert!(refused.message.contains("shutdown-join-sentinel"));
            let run = refused
                .run
                .expect("a shutdown failure must not erase a finished drive");
            assert_eq!(run.run_id, "finished-before-shutdown");
            assert_eq!(run.status, expected);
            assert_eq!(run.error.as_deref(), Some("drive-detail-sentinel"));
        }
    }

    #[test]
    fn a_shutdown_refusal_preserves_an_unaudited_report_over_mcp() {
        use hylla_runtime::run::DeclaredRunError;
        let refused = RuntimeWorkflowControl::refusal(DeclaredRunError::DriveAndShutdown {
            primary: Box::new(DeclaredRunError::Unaudited {
                report: Box::new(shutdown_report(hylla_workflow::RunStatus::Completed)),
                source: hylla_runtime::run_audit::RunAuditError::ByteOverflow {
                    workflow_run_id: "finished-before-shutdown".to_owned(),
                },
            }),
            shutdown: shutdown_failure(),
        });
        assert_eq!(refused.refusal, WorkflowRefusal::Unaudited);
        assert!(!refused.message.contains("shutdown-join-sentinel"));
        assert!(refused.message.contains("audit report was not recorded"));
        let run = refused
            .run
            .expect("the unaudited drive still returned a report");
        assert_eq!(run.run_id, "finished-before-shutdown");
        assert_eq!(run.status, "completed");
    }

    #[test]
    fn a_shutdown_refusal_preserves_primary_refusal_kinds_over_mcp() {
        use hylla_runtime::RuntimeError;
        use hylla_runtime::admission::AdmissionError;
        use hylla_runtime::run::DeclaredRunError;
        use hylla_workflow::EngineError;
        let cases = [
            (
                DeclaredRunError::Admission(AdmissionError::NotAdmitted),
                WorkflowRefusal::NotAdmitted,
            ),
            (
                DeclaredRunError::UnknownDefinition {
                    workflow_id: "missing".to_owned(),
                },
                WorkflowRefusal::UnknownDefinition,
            ),
            (
                DeclaredRunError::Runtime(Box::new(RuntimeError::Engine(
                    EngineError::GateNotWaiting {
                        run_id: "run".to_owned(),
                        step_key: "gate".to_owned(),
                        state: "answered",
                    },
                ))),
                WorkflowRefusal::GateNotWaiting,
            ),
            (
                DeclaredRunError::Runtime(Box::new(RuntimeError::Engine(
                    EngineError::GateExpired {
                        run_id: "run".to_owned(),
                        step_key: "gate".to_owned(),
                        deadline_ms: 1,
                    },
                ))),
                WorkflowRefusal::GateExpired,
            ),
            (
                DeclaredRunError::Runtime(Box::new(RuntimeError::Engine(
                    EngineError::GateWorkflowMismatch {
                        run_id: "run".to_owned(),
                        step_key: "gate".to_owned(),
                        recorded: "old".to_owned(),
                        driven: "new".to_owned(),
                    },
                ))),
                WorkflowRefusal::GateMismatch,
            ),
            (
                DeclaredRunError::FailedUnaudited {
                    run_id: "run".to_owned(),
                    report: None,
                    drive: Box::new(RuntimeError::Engine(EngineError::EmptyRunField {
                        field: "branch",
                    })),
                    source: Box::new(hylla_runtime::run_audit::RunAuditError::ByteOverflow {
                        workflow_run_id: "run".to_owned(),
                    }),
                },
                WorkflowRefusal::Unaudited,
            ),
            (
                DeclaredRunError::BoardEmbeddingShutdown(shutdown_failure()),
                WorkflowRefusal::Failed,
            ),
        ];
        for (primary, expected) in cases {
            let expected_message = if matches!(primary, DeclaredRunError::FailedUnaudited { .. }) {
                UNAUDITED_READS.to_owned()
            } else {
                primary.to_string()
            };
            let (refused, lines) = refused_and_logged(DeclaredRunError::DriveAndShutdown {
                primary: Box::new(primary),
                shutdown: shutdown_failure(),
            });
            assert_eq!(refused.refusal, expected);
            if expected == WorkflowRefusal::Unaudited {
                let run = refused.run.expect("the unaudited run stays named");
                assert_eq!(run.run_id, "run");
                assert_eq!(run.status, "failed");
            } else {
                assert!(refused.run.is_none());
            }
            assert_eq!(refused.message, expected_message);
            assert!(
                lines
                    .iter()
                    .any(|line| line.contains("shutdown-join-sentinel"))
            );
        }
    }

    #[test]
    fn shutdown_wrapped_projection_and_audit_failures_keep_private_words_in_the_log() {
        use hylla_runtime::RuntimeError;
        use hylla_runtime::run::{DeclaredRunError, UnprojectedRun};
        use hylla_runtime::run_audit::RunAuditError;
        use hylla_runtime::work_projection::ProjectionError;
        use hylla_storage::CasDriftCause;
        use hylla_work::WorkError;
        for cause in CasDriftCause::ALL {
            let projected = || {
                RuntimeError::from(ProjectionError::Work(WorkError::Storage(
                    hylla_storage::StorageError::CasDrift {
                        id: hylla_model::NodeIdBuilder::new(
                            &hylla_model::ArtifactRef::new("github.com/private/repo", "dev")
                                .expect("artifact"),
                        )
                        .build(),
                        cause,
                        detail: "private-drive-detail".to_owned(),
                    },
                )))
            };
            for unaudited in [false, true] {
                let primary = if unaudited {
                    DeclaredRunError::FailedUnaudited {
                        run_id: "finished-before-shutdown".to_owned(),
                        report: Some(Box::new(shutdown_report(
                            hylla_workflow::RunStatus::Completed,
                        ))),
                        drive: Box::new(projected()),
                        source: Box::new(RunAuditError::Audit(
                            hylla_audit::AuditError::CorruptRow {
                                run_id: Some("finished-before-shutdown".to_owned()),
                                detail: "private-audit-detail".to_owned(),
                            },
                        )),
                    }
                } else {
                    DeclaredRunError::Unprojected(Box::new(UnprojectedRun {
                        report: shutdown_report(hylla_workflow::RunStatus::Completed),
                        error: projected(),
                    }))
                };
                let (refused, lines) = refused_and_logged(DeclaredRunError::DriveAndShutdown {
                    primary: Box::new(DeclaredRunError::DriveAndShutdown {
                        primary: Box::new(primary),
                        shutdown: shutdown_failure(),
                    }),
                    shutdown: shutdown_failure(),
                });
                let race = matches!(
                    cause,
                    CasDriftCause::AnchorDrift
                        | CasDriftCause::TargetAbsent
                        | CasDriftCause::StaleSnapshot
                );
                let (message, kind) = if unaudited {
                    (UNAUDITED_READS, WorkflowRefusal::Unaudited)
                } else if race {
                    (DRIFT_TO_AN_AGENT, WorkflowRefusal::Failed)
                } else {
                    (BOARD_DATA_FAILED, WorkflowRefusal::ReadCannotComplete)
                };
                assert_eq!(refused.message, message, "{cause}");
                assert_eq!(refused.refusal, kind, "{cause}");
                let run = refused.run.expect("finished work must not be rerun");
                assert_eq!(run.status, "completed");
                assert_eq!(run.run_id, "finished-before-shutdown");
                for detail in ["private-drive-detail", "shutdown-join-sentinel"] {
                    assert!(
                        lines
                            .iter()
                            .any(|line| line.starts_with("level=ERROR ") && line.contains(detail)),
                        "{cause}: {lines:?}"
                    );
                }
                if unaudited {
                    assert!(
                        lines
                            .iter()
                            .any(|line| line.contains("private-audit-detail"))
                    );
                }
            }
        }

        let drift = WorkError::Drift {
            id: hylla_model::NodeIdBuilder::new(
                &hylla_model::ArtifactRef::new("github.com/private/repo", "dev").expect("artifact"),
            )
            .build(),
            expected: "00000000-0000-0000-0000-000000000000"
                .parse()
                .expect("uuid"),
            what: "private-column".to_owned(),
        };
        let (refused, lines) = refused_and_logged(DeclaredRunError::DriveAndShutdown {
            primary: Box::new(DeclaredRunError::Work(drift)),
            shutdown: shutdown_failure(),
        });
        assert_eq!(refused.message, DRIFT_TO_AN_AGENT);
        assert_eq!(refused.refusal, WorkflowRefusal::Failed);
        assert!(refused.run.is_none());
        assert!(
            lines
                .iter()
                .any(|line| line.contains("shutdown-join-sentinel"))
        );
    }

    #[test]
    fn no_flag_builds_no_watch_even_with_a_row() {
        assert!(
            board_channel(&channel_cascade(), Some(&pin("builder")), None)
                .expect("resolves")
                .is_none()
        );
        assert!(
            board_channel(&hylla_config::Cascade::new(), None, None)
                .expect("resolves")
                .is_none()
        );
    }

    #[test]
    fn the_flag_without_a_row_names_the_command() {
        let err = board_channel(&hylla_config::Cascade::new(), None, Some("orchestrator"))
            .expect_err("no interval refuses");
        assert!(
            format!("{err:#}").contains("hylla settings set board.channel"),
            "{err:#}"
        );
    }

    /// AC5: a PARTIAL authority tuple (`--artifact-id` without `--branch`/
    /// `--version-pin`) fails LOUD from [`run`] with the typed
    /// `authority-missing` condition BEFORE any storage/server is opened — the
    /// build happens first, so no db is touched. `env` is irrelevant
    /// because control never reaches `open_storage`.
    #[tokio::test]
    async fn partial_authority_tuple_fails_before_startup() {
        let args = ServeArgs {
            artifact_id: Some("github.com/me/foo".into()),
            branch: None,
            version_pin: None,
            version_range: None,
            session_id: None,
            shadow_id: None,
            card_id: None,
            agent_id: None,
            prompt_profile: None,
            board_channel: None,
        };
        let nothing = common::HostEnv::from_pairs(std::iter::empty::<(&str, &str)>());
        let err = run(&nothing, &args)
            .await
            .expect_err("partial tuple rejected");
        let mcp = err
            .downcast_ref::<McpError>()
            .expect("typed McpError survives the anyhow context");
        assert!(matches!(mcp, McpError::AuthorityMissing { .. }));
    }

    /// A version-pin spelling clap can't parse is rejected at ARG-parse time
    /// (typed `AuthorityParseError` Display), never silently coerced.
    #[test]
    fn version_pin_arg_rejects_unknown_scheme() {
        let err = "bogus".parse::<VersionPin>().unwrap_err();
        assert!(err.to_string().contains("invalid version_pin"));
    }

    /// The public CLI spellings preserve both nonblank identity axes exactly.
    /// They are NOT mutually exclusive: settings binds their full pair and
    /// rejects a later divergent pair.
    #[test]
    fn parses_the_full_shadow_session_identity_pair() {
        let parsed = ServeParser::parse_from([
            "serve",
            "--artifact-id",
            "github.com/me/foo",
            "--branch",
            "main",
            "--version-pin",
            "@LATEST",
            "--session-id",
            "session exact",
            "--shadow-id",
            "shadow exact",
        ]);
        assert_eq!(parsed.args.session_id.as_deref(), Some("session exact"));
        assert_eq!(parsed.args.shadow_id.as_deref(), Some("shadow exact"));
    }

    /// Route the fixture embedding declaration names. Never dialled: serve
    /// RESOLVES the declaration, and only an ingest would issue a request.
    const FIXTURE_EMBED_BASE_URL: &str = "http://127.0.0.1:1/v1";

    /// Declares a serve under a fresh tmp data root (so `settings.db` and the
    /// WAL land in the sandbox, never the cwd): the corpus at `db_path`, the
    /// `gdd` row (its `wal_dir` filled in), and — when `embed` — the complete
    /// embedding declaration serve requires. Every declaration is a row in the
    /// root's real `settings.db`; the environment names the root alone.
    async fn serve_root(
        dir: &std::path::Path,
        db_path: &str,
        mut gdd: serde_json::Value,
        embed: bool,
    ) -> common::HostEnv {
        let root = camino::Utf8PathBuf::from_path_buf(dir.join("state")).unwrap();
        std::fs::create_dir_all(&root).unwrap();
        let db = hylla_settings::SettingsDb::open(&root.join("settings.db"))
            .await
            .expect("open settings.db");
        gdd["wal_dir"] = serde_json::json!(dir.join("gdd-wal").to_str().unwrap());
        db.setting_set(
            hylla_config::STORAGE_ROW,
            &serde_json::json!({"db_path": db_path}),
        )
        .await
        .expect("write the storage row");
        db.setting_set(hylla_config::GDD_ROW, &gdd)
            .await
            .expect("write the gdd row");
        if embed {
            for (key, value) in hylla_test_support::embed_content_rows(FIXTURE_EMBED_BASE_URL) {
                db.setting_set(key, &serde_json::from_str(&value).expect("json row"))
                    .await
                    .expect("write the embedding row");
            }
        }
        common::HostEnv::with_data_dir(&root)
    }

    /// [`serve_root`] over an in-memory corpus with the embedding declared.
    async fn serve_config(dir: &std::path::Path, gdd: serde_json::Value) -> common::HostEnv {
        serve_root(dir, ":memory:", gdd, true).await
    }

    fn unrestricted_args() -> ServeArgs {
        ServeArgs {
            artifact_id: None,
            branch: None,
            version_pin: None,
            version_range: None,
            session_id: None,
            shadow_id: None,
            card_id: None,
            agent_id: None,
            prompt_profile: None,
            board_channel: None,
        }
    }

    fn bound_args(session_id: Option<&str>, shadow_id: Option<&str>) -> ServeArgs {
        ServeArgs {
            artifact_id: Some("github.com/me/foo".into()),
            branch: Some("main".into()),
            version_pin: Some(VersionPin::Latest),
            version_range: None,
            session_id: session_id.map(str::to_owned),
            shadow_id: shadow_id.map(str::to_owned),
            card_id: None,
            agent_id: None,
            prompt_profile: None,
            board_channel: None,
        }
    }

    /// WFAUTH-1: real serve construction carries the exact full identity pair
    /// into the lifetime-bound server scope. The real in-memory SQLite corpus,
    /// on-disk settings.db, and startup recovery all run.
    #[tokio::test]
    async fn full_authority_binds_the_exact_shadow_session_identity() {
        let dir = tempfile::tempdir().unwrap();
        let config = serve_config(dir.path(), serde_json::json!({})).await;
        let server = build_server(
            &config,
            &bound_args(Some("session exact"), Some("shadow exact")),
        )
        .await
        .expect("full authority and identity build");

        let identity = server
            .scope()
            .authority
            .as_ref()
            .and_then(|binding| binding.identity.as_ref())
            .expect("serve scope carries identity");
        assert_eq!(identity.session_id.as_deref(), Some("session exact"));
        assert_eq!(identity.shadow_id.as_deref(), Some("shadow exact"));
        assert!(dir.path().join("state").join("settings.db").is_file());
    }

    /// Identity is an authority extra: it never creates a free-floating bound
    /// writer. A data root that does not exist proves the typed tuple
    /// rejection wins before config resolution or storage startup.
    #[tokio::test]
    async fn identity_without_authority_fails_before_startup() {
        let dir = tempfile::tempdir().unwrap();
        let absent = common::HostEnv::with_data_dir(
            &camino::Utf8PathBuf::from_path_buf(dir.path().join("state")).unwrap(),
        );
        let args = ServeArgs {
            session_id: Some("session-1".into()),
            ..unrestricted_args()
        };

        let err = build_server(&absent, &args)
            .await
            .expect_err("identity without authority rejected");
        assert!(matches!(
            err.downcast_ref::<McpError>(),
            Some(McpError::AuthorityMissing { .. })
        ));
        assert!(!dir.path().join("state").exists());
    }

    /// A syntactically supplied but hollow identity pins no band. Even with a
    /// complete authority tuple it fails typed and before the absent data root
    /// can be read.
    #[tokio::test]
    async fn blank_identity_fails_before_startup() {
        let dir = tempfile::tempdir().unwrap();
        let absent = common::HostEnv::with_data_dir(
            &camino::Utf8PathBuf::from_path_buf(dir.path().join("state")).unwrap(),
        );
        let args = bound_args(Some("   "), Some(""));

        let err = build_server(&absent, &args)
            .await
            .expect_err("hollow identity rejected");
        assert!(matches!(
            err.downcast_ref::<McpError>(),
            Some(McpError::WriteIdentityRequired)
        ));
        assert!(!dir.path().join("state").exists());
    }

    /// A blank axis is absent rather than a distinct equality value; the other
    /// nonblank axis remains the exact identity.
    #[tokio::test]
    async fn blank_axis_normalizes_to_absent_beside_a_nonblank_axis() {
        let dir = tempfile::tempdir().unwrap();
        let config = serve_config(dir.path(), serde_json::json!({})).await;
        let server = build_server(&config, &bound_args(Some(" \t"), Some("shadow-1")))
            .await
            .expect("one nonblank axis is a valid identity");

        let identity = server
            .scope()
            .authority
            .as_ref()
            .and_then(|binding| binding.identity.as_ref())
            .expect("serve scope carries identity");
        assert_eq!(identity.session_id, None);
        assert_eq!(identity.shadow_id.as_deref(), Some("shadow-1"));
    }

    /// End-to-end serve construction: a full declaration (real tmp data root +
    /// in-memory corpus + `gdd` commit identity) resolves the identity, opens
    /// the REAL settings.db trust store, wires both into a [`HyllaServer`], and
    /// runs crash-recovery — all without serving a byte. Proves the identity +
    /// trust seams `run` depends on are reachable through `hylla serve` wiring.
    #[tokio::test]
    async fn full_identity_config_builds_a_wired_server() {
        let dir = tempfile::tempdir().unwrap();
        let config = serve_config(
            dir.path(),
            serde_json::json!({"commit_name": "Hylla Bot", "commit_email": "bot@hylla.io"}),
        )
        .await;

        let server = build_server(&config, &unrestricted_args())
            .await
            .expect("full config builds a wired server");
        // Unrestricted manual-serve surface: every committed tool is visible
        // (proves the built server is live, not a stub).
        assert!(server.scope().allows_tool("hylla_gdd_commit"));
        // The trust store the build wired is the REAL on-disk settings.db.
        assert!(dir.path().join("state").join("settings.db").is_file());
    }

    /// A serve config with an in-memory corpus + no commit identity still
    /// builds: boot never blocks non-GDD usage (the commit leg alone rejects at
    /// call time). The real trust store is wired regardless.
    #[tokio::test]
    async fn config_without_identity_still_builds() {
        let dir = tempfile::tempdir().unwrap();
        let config = serve_config(dir.path(), serde_json::json!({})).await;
        build_server(&config, &unrestricted_args())
            .await
            .expect("no-identity config still builds");
        assert!(dir.path().join("state").join("settings.db").is_file());
    }

    /// FAIL-LOUD guard on the audit store: an `audit.db` path that cannot be
    /// opened aborts the build carrying the real driver error, never degrading to
    /// the unwired handle. A directory occupying the path is the deterministic
    /// unopenable case; the alternative — serving on — would answer
    /// `AuditNotConfigured` to an operator who believes auditing is on.
    #[tokio::test]
    async fn unopenable_audit_db_fails_loud_rather_than_serving_unwired() {
        let dir = tempfile::tempdir().unwrap();
        let config = serve_config(dir.path(), serde_json::json!({})).await;
        std::fs::create_dir_all(dir.path().join("state").join("audit.db")).unwrap();

        let err = build_server(&config, &unrestricted_args())
            .await
            .expect_err("an unopenable audit store must not be served over");
        assert!(
            format!("{err:#}").contains("open audit db at"),
            "expected the audit-open context on the failure chain, got {err:#}"
        );
    }

    /// The server always starts: an otherwise-complete config with NO
    /// `models.embed_content` builds a wired server that holds the typed
    /// [`hylla_ingest::ContentRuntimeError::CorpusWidthUnresolved`] for the
    /// tools that need an embedding, and serves everything else.
    #[tokio::test]
    async fn undeclared_embed_content_serves_and_holds_the_reason() {
        let dir = tempfile::tempdir().unwrap();
        let config = serve_root(dir.path(), ":memory:", serde_json::json!({}), false).await;

        let server = build_server(&config, &unrestricted_args())
            .await
            .unwrap_or_else(|e| panic!("the server must start without embeddings: {e:#}"));
        assert!(
            matches!(
                server.embedding_unavailable(),
                Some(hylla_ingest::ContentRuntimeError::CorpusWidthUnresolved)
            ),
            "got {:?}",
            server.embedding_unavailable()
        );
        assert!(
            server.storage().vector().is_none(),
            "a corpus with no declared width opens without vectors"
        );
    }

    /// The startup notice names the missing declaration, says what still
    /// works, and names every tool that refuses; nothing is said when every
    /// embedding resolves.
    #[test]
    fn the_startup_notice_names_what_is_off_and_why() {
        let none = BTreeMap::new();
        assert!(embedding_notice(&none, None, None).is_empty());
        assert!(embedding_notice(&none, None, Some(("embed_board", None))).is_empty());

        let left_out = BTreeMap::from([("models.summarize".to_owned(), "not a string".to_owned())]);
        let rows = embedding_notice(&left_out, None, None);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert!(
            rows[0].contains("settings.db row `models.summarize`")
                && rows[0].contains("not a string"),
            "{rows:?}"
        );

        let content = embedding_notice(
            &none,
            Some(&hylla_ingest::ContentRuntimeError::ApiKeyEnvVarUnset {
                algo: "embed_content".to_owned(),
                var: "NOTICE_TEST_KEY".to_owned(),
            }),
            None,
        );
        let text = content.join("\n");
        for part in [
            "embeddings are off",
            "NOTICE_TEST_KEY",
            "board, cards, comments, questions and keyword search work",
            "hylla_ingest",
            "hylla_submit_summary",
            "hylla_search",
            "hylla_query",
            "hylla_submit_concepts",
            "hylla_concept_refine",
        ] {
            assert!(text.contains(part), "{part:?} missing from {text}");
        }

        let board = embedding_notice(
            &none,
            None,
            Some((
                "embed_board",
                Some(&hylla_ingest::ContentRuntimeError::MissingTokenizer {
                    algo: "embed_board".to_owned(),
                }),
            )),
        );
        assert_eq!(board.len(), 1, "{board:?}");
        assert!(
            board[0].contains("models.embed_board.tokenizer"),
            "{board:?}"
        );
    }

    /// The tables `SqliteStorage::ensure_schema` leaves on a VECTOR-LESS store:
    /// its DDL tables plus the FTS5 virtual table. `node_embeddings` is
    /// deliberately absent — an unconfigured width creates no vector table — so
    /// it appearing here is a difference [`assert_rowless_whole_schema`]
    /// reports rather than a case it tolerates.
    const RESIDUE_TABLES: [&str; 13] = [
        "activation",
        "artifact_mutation_epochs",
        "artifacts",
        "doi_nodes",
        "edges",
        "external_facts",
        "graph_high_water_floors",
        "ingest_checkpoints",
        "nodes",
        "nodes_fts",
        "snapshot_versions",
        "snapshots",
        "summary_replacements_due",
    ];

    /// The suffixes an FTS5 vtab appends to its own name for private storage,
    /// as this residue reports them.
    ///
    /// Bounds [`residue_tables`]'s shadow filter. A suffix outside this set —
    /// FTS5 growing a new one, or a corpus table that merely shares a vtab's
    /// name prefix — stays in the inventory and reddens the set equality, which
    /// is the direction that keeps a whole namespace from going unchecked.
    const VTAB_SHADOW_SUFFIXES: [&str; 5] = ["config", "content", "data", "docsize", "idx"];

    /// The residue's OWN table inventory, read out of `sqlite_master`.
    ///
    /// Drops SQLite's internal tables and the shadow tables a virtual table
    /// owns: FTS5 bookkeeping is the vtab's private storage, carries rows of
    /// its own, and is not schema this adapter declares. A shadow is a vtab name
    /// the same query returned, an underscore, and one of
    /// [`VTAB_SHADOW_SUFFIXES`] — the vtab half widens with the inventory, the
    /// suffix half bounds the filter to the names FTS5 is known to mint, so a
    /// table sharing a vtab's prefix under some other suffix reaches the
    /// equality instead of being discarded by prefix alone.
    fn residue_tables(conn: &rusqlite::Connection) -> Vec<String> {
        let mut declared: Vec<String> = Vec::new();
        let mut vtabs: Vec<String> = Vec::new();
        let rows: Vec<(String, Option<String>)> = conn
            .prepare(
                r"SELECT name, sql FROM sqlite_master
                  WHERE type = 'table' AND name NOT LIKE 'sqlite\_%' ESCAPE '\'
                  ORDER BY name",
            )
            .expect("prepare the residue table inventory")
            .query_map((), |row| Ok((row.get(0)?, row.get(1)?)))
            .expect("read the residue table inventory")
            .collect::<Result<_, _>>()
            .expect("next sqlite_master row");
        for (name, ddl) in rows {
            if ddl.is_some_and(|ddl| {
                ddl.trim_start()
                    .to_ascii_uppercase()
                    .starts_with("CREATE VIRTUAL TABLE")
            }) {
                vtabs.push(name.clone());
            }
            declared.push(name);
        }
        declared.retain(|name| {
            !vtabs.iter().any(|vtab| {
                name.strip_prefix(vtab)
                    .and_then(|rest| rest.strip_prefix('_'))
                    .is_some_and(|suffix| VTAB_SHADOW_SUFFIXES.contains(&suffix))
            })
        });
        declared
    }

    /// The column [`assert_rowless_whole_schema`] names on one residue table,
    /// carrying the `table_info` facts that qualified it so the caller asserts
    /// the property rather than trusting this selection.
    struct ProbeColumn {
        name: String,
        notnull: bool,
        rowid_alias: bool,
        virtual_table: bool,
    }

    /// Whether `table` was declared `CREATE VIRTUAL TABLE`, read from its own
    /// DDL rather than inferred from column metadata: a plain table may also
    /// declare a column with an empty type, so the metadata shape does not
    /// separate the two.
    fn is_virtual_table(conn: &rusqlite::Connection, table: &str) -> bool {
        conn.query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [table],
            |row| row.get::<_, Option<String>>(0),
        )
        .unwrap_or_else(|err| panic!("read {table} ddl: {err}"))
        .is_some_and(|ddl| {
            ddl.trim_start()
                .to_ascii_uppercase()
                .starts_with("CREATE VIRTUAL TABLE")
        })
    }

    /// The column the residue probe names on `table`: the first one declared
    /// that is neither a rowid alias nor nullable.
    ///
    /// A rowid alias rides in every index over the table by construction, so a
    /// probe naming it can be answered from an index, and this proof is about
    /// the rows the table itself holds. `external_facts` declares
    /// `rowid INTEGER PRIMARY KEY` first and `idx_external_facts_doi` carries
    /// that rowid, so picking by POSITION lands on the aliased column.
    ///
    /// Selection ranges over whatever `PRAGMA table_info` reports for whichever
    /// tables the inventory returned, so a table joining the residue later is
    /// judged by the same property without being written down here. Panics
    /// naming the table when nothing it declares qualifies: falling back to a
    /// constant, to position, or to the rowid would reinstate the hazard while
    /// reading as repaired.
    ///
    /// UNCOVERED BY THIS CHOICE. A virtual table declares its columns without
    /// constraint metadata — `table_info` reports `notnull` 0 for each
    /// `nodes_fts` column — so the nullability half is unmeasurable there and
    /// the rowid half carries the selection alone. Rowid-alias detection is
    /// also deliberately conservative: a composite key whose leading column is
    /// `INTEGER` is skipped rather than named, which costs a candidate column
    /// and adds nothing to the probe.
    fn probe_column(conn: &rusqlite::Connection, table: &str) -> ProbeColumn {
        let virtual_table = is_virtual_table(conn, table);
        // `(name, declared type, notnull, pk)` per declared column.
        let columns: Vec<(String, String, i64, i64)> = conn
            .prepare(&format!(r#"PRAGMA table_info("{table}")"#))
            .unwrap_or_else(|err| panic!("read {table} columns: {err}"))
            .query_map((), |row| {
                Ok((row.get(1)?, row.get(2)?, row.get(3)?, row.get(5)?))
            })
            .unwrap_or_else(|err| panic!("read {table} columns: {err}"))
            .collect::<Result<_, _>>()
            .expect("next table_info row");
        for (name, declared, notnull, keyed) in columns {
            let (notnull, keyed) = (notnull != 0, keyed != 0);
            let rowid_alias = matches!(
                name.to_ascii_lowercase().as_str(),
                "rowid" | "oid" | "_rowid_"
            ) || (keyed && declared.trim().eq_ignore_ascii_case("INTEGER"));
            if rowid_alias || !(notnull || virtual_table) {
                continue;
            }
            return ProbeColumn {
                name,
                notnull,
                rowid_alias,
                virtual_table,
            };
        }
        panic!(
            "{table} declares nothing the residue probe may name — its columns are rowid aliases or nullable, and a fallback would hide rows behind a covering index"
        )
    }

    /// The residue proof: its table set EQUALS [`RESIDUE_TABLES`] — a missing
    /// table and an unexpected extra one both fail — and each table in the set
    /// the residue itself reported holds zero rows.
    ///
    /// Rowlessness ranges over the ENUMERATED set, so a table added to the
    /// adapter's DDL later is covered the moment the set equality is updated.
    /// The probe names a column [`probe_column`] SELECTED BY PROPERTY — not a
    /// rowid alias, and declared `NOT NULL` where the table carries constraint
    /// metadata. A named column is not a count, so the count ban this file
    /// inherits still holds.
    ///
    /// WHAT THE LOOP ENFORCES, over the inventory the residue itself reported
    /// rather than over a list of table names: the selected column is not a
    /// rowid alias, and it is non-nullable on tables that declare
    /// nullability. `external_facts` gets a second, separately named assertion
    /// because it is the live case — it leads with `rowid INTEGER PRIMARY KEY`
    /// and `idx_external_facts_doi` carries that rowid, so a positional pick
    /// there is answerable from an index and would vanish into a passing
    /// aggregate. Its presence in the inventory is asserted too, so the case
    /// stays run rather than skipped.
    ///
    /// WHAT THE LOOP LEAVES OPEN: nullability on a virtual table, which
    /// declares none, and the plan the engine actually chooses, which this
    /// asserts nothing about.
    fn assert_rowless_whole_schema(conn: &rusqlite::Connection) {
        let tables = residue_tables(conn);
        assert_eq!(
            tables.iter().map(String::as_str).collect::<Vec<_>>(),
            RESIDUE_TABLES,
            "the residue's table set"
        );
        let mut probed_external_facts = false;
        for table in &tables {
            let column = probe_column(conn, table);
            assert!(
                !column.rowid_alias,
                "the residue probe on {table} named the rowid alias {}, which an index over {table} carries by construction",
                column.name
            );
            assert!(
                column.notnull || column.virtual_table,
                "the residue probe on {table} named the nullable column {}",
                column.name
            );
            if table == "external_facts" {
                probed_external_facts = true;
                assert_ne!(
                    column.name.to_ascii_lowercase(),
                    "rowid",
                    "external_facts leads with its rowid alias and idx_external_facts_doi carries it, so a probe naming the rowid is answerable from that index"
                );
            }
            let holds_a_row = conn
                .prepare(&format!(
                    r#"SELECT "{}" FROM "{table}" LIMIT 1"#,
                    column.name
                ))
                .unwrap_or_else(|err| panic!("probe {table} for rows: {err}"))
                .exists(())
                .expect("next probe row");
            assert!(!holds_a_row, "the reject wrote a row into {table}");
        }
        assert!(
            probed_external_facts,
            "external_facts left the residue inventory and took its regression case with it"
        );
    }

    /// The same start on the DEFAULT on-disk corpus route, where the
    /// `:memory:` arm above cannot see the filesystem at all: the corpus opens
    /// schema'd and vector-less, and starting writes no corpus row.
    ///
    /// [`assert_rowless_whole_schema`] is the residue oracle; it runs twice,
    /// once before and once after an explicit `ANALYZE`, because a residue
    /// claim that flips with planner state proves nothing about rows.
    #[tokio::test]
    async fn undeclared_embed_content_serves_on_an_on_disk_corpus_and_writes_no_corpus_row() {
        let dir = tempfile::tempdir().unwrap();
        let corpus = dir.path().join("corpus").join("hylla.db");
        let config = serve_root(
            dir.path(),
            corpus.to_str().unwrap(),
            serde_json::json!({}),
            false,
        )
        .await;

        let server = build_server(&config, &unrestricted_args())
            .await
            .unwrap_or_else(|e| panic!("the server must start without embeddings: {e:#}"));
        assert!(
            matches!(
                server.embedding_unavailable(),
                Some(hylla_ingest::ContentRuntimeError::CorpusWidthUnresolved)
            ),
            "got {:?}",
            server.embedding_unavailable()
        );
        drop(server);
        assert!(corpus.is_file(), "the corpus is opened on disk");
        let residue = rusqlite::Connection::open(&corpus).expect("the corpus reopens");
        assert_rowless_whole_schema(&residue);
        residue
            .execute_batch("ANALYZE")
            .expect("ANALYZE the corpus");
        assert_rowless_whole_schema(&residue);
    }

    #[tokio::test]
    async fn rowless_schema_oracle_rejects_a_graph_high_water_floor() {
        let dir = tempfile::tempdir().unwrap();
        let corpus = dir.path().join("corpus").join("hylla.db");
        let config = serve_root(
            dir.path(),
            corpus.to_str().unwrap(),
            serde_json::json!({}),
            false,
        )
        .await;
        drop(build_server(&config, &unrestricted_args()).await.unwrap());
        let conn = rusqlite::Connection::open(&corpus).unwrap();
        assert_rowless_whole_schema(&conn);
        conn.execute(
            "INSERT INTO graph_high_water_floors(scope_kind,artifact_id,branch,floor) VALUES ('artifact','residue-control','main',1)",
            [],
        )
        .unwrap();
        let rejection = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            assert_rowless_whole_schema(&conn);
        }))
        .expect_err("a floor row must fail the same rowlessness oracle");
        let message = rejection
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| rejection.downcast_ref::<&str>().copied())
            .expect("oracle panic text");
        assert!(message.contains("the reject wrote a row into graph_high_water_floors"));
    }

    /// A PARTIAL commit identity (`commit_name` without `commit_email`) fails
    /// LOUD at serve construction with the typed
    /// [`hylla_config::ConfigError::PartialGitIdentity`] — never a silent
    /// half-signature, never a byte served.
    #[tokio::test]
    async fn partial_identity_config_fails_loud_before_serving() {
        let dir = tempfile::tempdir().unwrap();
        let config =
            serve_config(dir.path(), serde_json::json!({"commit_name": "Only Name"})).await;

        let err = build_server(&config, &unrestricted_args())
            .await
            .expect_err("partial identity rejected");
        let cfg = err
            .downcast_ref::<hylla_config::ConfigError>()
            .expect("typed ConfigError survives anyhow context");
        assert!(
            matches!(cfg, hylla_config::ConfigError::PartialGitIdentity { .. }),
            "partial identity must be a typed PartialGitIdentity, got {cfg:?}"
        );
    }
}
