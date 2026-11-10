//! `hylla workflow run <workflow-id>` — ADMITS the presented capability against
//! the requested scope, resolves the DECLARED workflow definition named by
//! `workflow-id` out of `settings.db`, composes the spawner and the run over the
//! declarations the config cascade supplies, and DRIVES that run to a terminal
//! disposition, projecting the run into `work.db` as its events arrive.
//!
//! HARDCODE NOTHING (HYLLA.md §1, supreme): `workflow_id` NAMES a
//! user-declared definition; nothing about a workflow's shape — no route, no
//! fusion, no judge, no hook, no taxonomy — appears in this module, and every
//! resource bound, policy root and path comes off the cascade. A missing
//! declaration is a fail-loud error, NEVER a compiled-in default.
//!
//! Every spawn-scoped value comes off a declaration: each step's task text is the
//! body its DECLARED prompt key names, each route's pin tools are what its
//! declared upstream advertises when probed, and credentials are read at spawn
//! from the variable NAMES the profiles declare. A key, route or variable that
//! resolves to nothing is refused by name before anything is driven.
//!
//! ADMISSION FIRST, before the settings read and before anything is composed: a
//! request nobody granted must not be able to prove a definition exists by which
//! error it gets back, nor touch state before its authority is checked.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use clap::Args;
use clap::builder::NonEmptyStringValueParser;
use hylla_config::resolve_workflow_run_bounds;
use hylla_model::ArtifactRef;
use hylla_runtime::admission::admit;
use hylla_runtime::run::{
    RunComposition, SpawnerComposition, admit_run, drive_projected, resolve_spawner,
};
use hylla_runtime::run_audit::audit_drive_end;
use hylla_runtime::serve_binding::RunServe;
use hylla_runtime::step::{probe_route_inputs, render_step_prompts};
use hylla_runtime::work_projection::WorkProjection;
use hylla_work::{Author, WorkGraph};
use hylla_workflow::{
    CancelToken, EventEmitter, RetryPolicy, RunReport, RunStatus, SuspendedGate, WorkflowDefinition,
};
use serde::Serialize;

use crate::cmd::common;

/// Who the work graph records as writing a CLI run's board rows: this surface, so a row is
/// traceable to the process that projected it.
const PROJECTION_AUTHOR: &str = "hylla workflow run";

/// CLI arguments for `hylla workflow run`.
#[derive(Debug, Args)]
pub struct WorkflowArgs {
    /// Id of a workflow definition DECLARED in `settings.db`. Never a
    /// compiled-in workflow name; an unknown id fails loud.
    pub workflow_id: String,
    /// Stable artifact identifier — half of the `ArtifactRef` identity pair
    /// every read/write this run performs is scoped to.
    #[arg(long)]
    pub artifact_id: String,
    /// The branch this run pins to. MANDATORY and non-empty (HYLLA.md §1:
    /// `ArtifactRef{artifact_id, branch}` is a mandatory non-empty pair) —
    /// unlike `hylla ingest`, there is deliberately NO `main` default, because
    /// silently defaulting the branch of an agent-executing run would grant
    /// authority over a line the operator never named.
    #[arg(long, value_parser = NonEmptyStringValueParser::new())]
    pub branch: String,
    /// Snapshot (ingest-count band) this run's graph reads pin to.
    #[arg(long)]
    pub snapshot: i64,
    /// Capability VALUE authorizing the run. MANDATORY and non-empty:
    /// admission admits ONLY on a presented capability — no unauthenticated
    /// fallback — so a run with no capability has no authority to be admitted
    /// under, and an empty string would be authority in name only.
    ///
    /// SECRET-CLASS: it is never logged, never persisted, and never
    /// interpolated into an error message — only a hash of it may ever reach
    /// disk. A value that reaches disk is a breach, so this module reads the
    /// field exactly once, hands it to [`admit`] BY REFERENCE, and keeps it out
    /// of every `Report`, `tracing` call and `context()` string on every arm.
    #[arg(long, value_parser = NonEmptyStringValueParser::new())]
    pub capability: String,
    /// Replay seed pinning every conditional predicate's deterministic clock and
    /// rng for THIS run. MANDATORY with NO default, exactly as `--branch` is:
    /// the seed is part of a run's replay identity, so a compiled one would pin
    /// every run ever executed on this install to a single identity and make one
    /// run's conditional cache entries hit under another's inputs. An absent
    /// seed is a typed clap refusal, never a value Hylla picked.
    #[arg(long)]
    pub hook_seed: u64,
}

/// What `hylla workflow run` tells the operator: the DECLARATION it resolved and
/// the RUN it drove.
///
/// The run id is the join key into the `settings.db` workflow event log the
/// emitter wrote — the durable evidence the run happened — so an operator (or a
/// test) can read the log for exactly the run they were told about.
///
/// Carries neither the `definition` body (an unbounded user declaration) nor
/// `--capability` (secret-class: never logged, never persisted, never reported).
#[derive(Debug, Serialize)]
pub struct WorkflowRunReport {
    /// The declared id that was resolved and run.
    pub workflow_id: String,
    /// The declaration's human-facing name.
    pub name: String,
    /// The definition-format schema version the declaration carries.
    pub schema_version: i64,
    /// The admitted run's id — the `run_id` every event row carries.
    pub run_id: String,
    /// Terminal disposition of the driven run.
    pub status: RunStatus,
    /// What the run produced (`{step_id: output}` at its root) when it completed; null for every
    /// other disposition, whose reason is in `error` or `suspended`.
    pub output: Option<serde_json::Value>,
    /// Failure detail when the disposition is `failed`. Reported rather than
    /// dropped: a disposition whose reason is invisible is a silent cap.
    pub error: Option<String>,
    /// The gate the run waits at when the disposition is `suspended`: without
    /// it the caller could not name the gate an answer resumes.
    pub suspended: Option<SuspendedGate>,
}

impl WorkflowRunReport {
    /// The report of one drive of the declaration `workflow_id` names.
    ///
    /// Only a completed run reports an output: for any other disposition the engine's value is
    /// no settled result, and a caller could mistake a partial one for it.
    #[must_use]
    pub fn from_drive(
        workflow_id: String,
        name: String,
        schema_version: i64,
        driven: RunReport,
    ) -> Self {
        let RunReport {
            run_id,
            status,
            output,
            content_hash: _,
            error,
            suspended,
        } = driven;
        Self {
            workflow_id,
            name,
            schema_version,
            run_id,
            status,
            output: (status == RunStatus::Completed).then_some(output),
            error,
            suspended,
        }
    }
}

/// Admits the presented capability, resolves `args.workflow_id` to its declared
/// [`WorkflowDefinition`] under the `settings.db` that `hylla-config`'s cascade
/// (via [`common::open_settings_db`], the SOLE env/config reader — never
/// `std::env` here) locates, composes the spawner and the run over the declared
/// bounds and paths, and DRIVES the admitted run to a terminal disposition.
///
/// ADMISSION RUNS TWICE, and both calls are read-only. The first is the AUTHORITY
/// GATE and is what fixes the ordering: it runs before `settings.db` is opened,
/// so an unauthorized caller cannot learn from the error shape whether a
/// definition exists. The second, [`admit_run`], is the PROOF MINT — it is the
/// only constructor of the unforgeable `AdmittedRun`, and it binds the admitted
/// lineage to the definition that was loaded, so assembly cannot later be handed a
/// different one. Neither call mutates, so the repetition costs a lookup and buys
/// both properties.
///
/// EVERY resource bound — the upstream probe ceiling included — the run tree and
/// the step-cache root are RESOLVED from the cascade, and each route's lagom
/// ceiling and deny set from `settings.db`; this module picks none of them.
///
/// Resolution goes through [`WorkflowDefinition::load_stored`], never the raw
/// `workflow_defs` row: the row's indexed `id`/`schema_version` columns are
/// UNVERIFIED against the serialized body, so a naive read would hand the caller
/// a declaration whose envelope and content disagree. Composite references
/// (`judge`, `fusion`, a user's own) lower to the six step kinds there, so a
/// stored declaration naming an undeclared composite fails loud with nothing
/// spawned. The typed
/// [`hylla_workflow::WorkflowPersistError`] survives the `anyhow` context, so a
/// caller can branch on WHY rather than string-match.
///
/// Validates the authority tuple FIRST: [`ArtifactRef::new`] rejects an empty
/// `artifact_id`/`branch` before any db is opened, so a malformed scope can
/// never reach storage or an admission comparison.
///
/// [`admit`] decides authority — what it compares is stated once, at its own
/// docstring, and deliberately not restated here. The presented token crosses
/// into it BY REFERENCE and never past it: only its digest reaches `audit.db`,
/// and no [`hylla_runtime::admission::AdmissionError`] variant carries it.
///
/// The audit db is OPENED, never bootstrapped: a directory this command created
/// would be an admission store no mint ever wrote, and every request against it
/// would be refused for the wrong reason.
///
/// # Errors
/// Empty/invalid `--artifact-id`/`--branch`, audit-db resolution/open failure,
/// a refused capability, settings-db open failure, a stored declaration that
/// fails the envelope/schema-version/validation gates, no definition declared
/// under `workflow_id`, an undeclared or invalid run bound, a
/// step whose prompt key renders nothing, a step whose kind no route declares,
/// an upstream that cannot be probed, an unset declared credential or upstream
/// variable, a `work.db` that cannot be opened under the declared write
/// contention, a projection refusal (an undeclared event or column, a card
/// another writer moved first), or an engine fault that stopped the run
/// being driven at all. A run that was driven and FAILED is an `Ok` report
/// carrying that disposition, never an `Err`.
pub async fn run(env: &common::HostEnv, args: WorkflowArgs) -> anyhow::Result<WorkflowRunReport> {
    let artifact = ArtifactRef::new(args.artifact_id, args.branch)
        .context("construct ArtifactRef from --artifact-id/--branch")?;
    let id = args.workflow_id;
    // Read-only: every declaration this run resolves, so the corpus check below
    // sees a `storage` row as surely as the servers the run starts would. A
    // `models.*`/`providers.*` row that cannot be read is left out, as each
    // server leaves it out and names it at its own start: it never stops the
    // run (DL-627).
    let cascade = common::build_cascade_leaving_out_unreadable(env).await?;
    let dirs = hylla_config::resolve_data_dirs(&cascade, None)
        .context("resolve hylla data directories")?;
    // First, so a split corpus spends no grant and mints no state.
    hylla_runtime::serve_binding::refuse_corpus_override(&dirs)?;
    let audit_path = dirs.audit_db().path;
    let audit = common::open_audit_at(&cascade, &audit_path).await?;
    // The context names the REQUESTED tuple and nothing read out of the grant:
    // every value here came from this caller's own argv, so echoing it tells
    // the caller only what it already said.
    admit(
        &audit,
        &args.capability,
        &id,
        &artifact.artifact_id,
        &artifact.branch,
        args.snapshot,
    )
    .await
    .with_context(|| {
        format!(
            "admit workflow {id} at scope {}/{} @{}",
            artifact.artifact_id, artifact.branch, args.snapshot
        )
    })?;

    let db = common::open_settings_db(env).await?;
    // After admission, so an ungranted request mints no state. The seed never reverts a user's
    // edit, and never resurrects a composite they deleted.
    hylla_workflow::seed_shipped_defaults(&db)
        .await
        .context("seed the shipped default workflow definitions, composites and prompts")?;
    let seeded = db
        .seed_default_agent_routes()
        .await
        .context("seed the shipped default harness profiles and agent routes")?;
    for row in &seeded.edited_kept {
        tracing::warn!("{}", hylla_settings::kept_edit_warning(row));
    }
    let definition = WorkflowDefinition::load_stored(&db, &id)
        .await
        .with_context(|| format!("read declared workflow {id} from settings.db"))?
        .with_context(|| {
            format!(
                "no workflow declared under id {id} in settings.db (scope {}/{} @{})",
                artifact.artifact_id, artifact.branch, args.snapshot
            )
        })?;
    let admitted = admit_run(
        &audit,
        &args.capability,
        definition,
        &artifact.artifact_id,
        &artifact.branch,
        args.snapshot,
    )
    .await
    .with_context(|| format!("bind the admitted lineage of workflow {id} to its declaration"))?;
    // Before anything runs, so a caller can poll the run while this process drives it; on
    // stderr, so the `--json` stdout stays the one report.
    eprintln!("hylla workflow run: started run {}", admitted.run_id());
    let name = admitted.definition().name.clone();
    let schema_version = admitted.definition().schema_version;

    let bounds = resolve_workflow_run_bounds(&cascade)
        .context("resolve the declared workflow-run bounds")?;
    // Prompts first: a registry read refuses a bad key before the probe starts a process per
    // route.
    let prompts = render_step_prompts(&db, admitted.definition())
        .await
        .context("render the declared steps' prompts")?;
    // Every server this run starts reads THIS process's store, under the profile its artifact
    // was ingested with — never the platform default a cleared environment would resolve.
    // Settings rows included: the embedding provider is the one the servers themselves resolve.
    let serve_cascade = cascade.clone();
    let gate = common::own_gate()?;
    let serve = RunServe::resolve(
        &db,
        &dirs,
        &serve_cascade,
        &artifact.artifact_id,
        &artifact.branch,
        gate.clone(),
    )
    .await
    .context("resolve what this run binds on every server it starts")?;
    let run_root = dirs.agent_runs().path.into_string();
    let route_inputs = probe_route_inputs(
        &db,
        admitted.definition(),
        Duration::from_millis(bounds.upstream_probe_ms.value),
        &serve,
        &run_root,
    )
    .await
    .context("probe the declared routes' upstream tool schemas")?;
    let spawner = resolve_spawner(
        &admitted,
        SpawnerComposition {
            settings: db.clone(),
            prompts,
            audit: audit.clone(),
            run_root,
            route_inputs,
            spawn_concurrency: bound(&bounds.spawn_concurrency.value, "spawn_concurrency")?,
            serve,
            gate,
        },
    )
    .await
    .context("resolve the declared steps, routes and credentials into a spawner")?;
    let spawner = match hylla_runtime::command_step::resolve_commands(
        &db,
        admitted.definition(),
        audit.clone(),
        dirs.command_output().path.into_string(),
        bound(&bounds.spawn_concurrency.value, "spawn_concurrency")?,
    )
    .await
    .context("resolve the saved commands the definition's command steps name")?
    {
        Some(commands) => spawner.with_commands(commands),
        None => spawner,
    };

    // Opened before anything is driven: a run the board cannot follow is refused up front
    // rather than executed unseen.
    let work_path = dirs.work_db().path;
    if let Some(parent) = work_path.parent()
        && !parent.as_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("create parent directory for work db {work_path}"))?;
    }
    let work = WorkGraph::open(&dirs, &cascade)
        .await
        .with_context(|| format!("open work db at {work_path}"))?;
    let projection = WorkProjection::new(
        work,
        db.clone(),
        Author::new(PROJECTION_AUTHOR).context("name the projection's author")?,
        admitted.record().workflow_run_id.clone(),
    );

    let emitter = Arc::new(EventEmitter::new(
        db,
        bound(&bounds.emitter_capacity.value, "emitter_capacity")?,
    ));
    let run_id = admitted.run_id().to_owned();
    let drive = drive_projected(
        &admitted,
        RunComposition {
            spawner,
            step_cache_root: dirs.step_cache().path.into_std_path_buf(),
            step_concurrency: bound(&bounds.step_concurrency.value, "step_concurrency")?,
            emitter: emitter.clone(),
            hook_seed: args.hook_seed,
            retry: RetryPolicy {
                max_retries: bounds.max_retries.value,
                base_backoff_ms: bounds.base_backoff_ms.value,
                max_backoff_ms: bounds.max_backoff_ms.value,
            },
        },
        projection,
        CancelToken::new(),
    )
    .await;
    let audited = match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(now) => {
            let now_ms = i64::try_from(now.as_millis()).unwrap_or(i64::MAX);
            audit_drive_end(&audit, drive.end(&run_id), &id, now_ms)
                .await
                .map_err(anyhow::Error::new)
        }
        Err(clock) => Err(anyhow::Error::new(clock).context("read the clock")),
    };
    let driven = match (drive.into_result(), audited) {
        (Ok((driven, _projection)), Ok(_)) => driven,
        (Ok((driven, _)), Err(audit_err)) => {
            return Err(audit_err.context(unaudited(&driven.run_id, &id, driven.status)));
        }
        (Err(drive_err), Ok(_)) => {
            return Err(anyhow::Error::new(drive_err).context(format!(
                "drive admitted run of workflow {id} and project it into work.db"
            )));
        }
        (Err(drive_err), Err(audit_err)) => {
            return Err(audit_err.context(format!(
                "workflow run {run_id} of {id} ended in error ({:#}) and its audit report was \
                 not recorded",
                anyhow::Error::new(drive_err)
            )));
        }
    };

    Ok(WorkflowRunReport::from_drive(
        id,
        name,
        schema_version,
        driven,
    ))
}

/// The refusal for a run that finished but was not audited. It names the run and its disposition,
/// so the caller does not run finished work again.
fn unaudited(run_id: &str, workflow_id: &str, status: hylla_workflow::RunStatus) -> String {
    format!(
        "workflow run {run_id} of {workflow_id} finished {status:?} but its audit report was not \
         recorded"
    )
}

/// Narrows a resolved `u64` bound to the `usize` its consumer takes, fail-loud.
///
/// `as` would truncate on a 32-bit host and hand the engine a bound the operator
/// never declared — silently, and in the direction that schedules less work.
fn bound(value: &u64, key: &str) -> anyhow::Result<usize> {
    usize::try_from(*value)
        .with_context(|| format!("declared workflow.run.{key} = {value} exceeds this host's usize"))
}

/// The run itself, against the real `hylla serve`, is driven in `tests/workflow_run_command.rs`:
/// only an integration test has the binary to serve with.
#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    /// Flattens the `Args` fragment so a refusal here is attributable to the arg
    /// contract alone, independent of dispatch wiring; the same cases through the
    /// wired `Cli` tree are locked in `cmd::mod`.
    #[derive(Debug, Parser)]
    struct Harness {
        #[command(flatten)]
        args: WorkflowArgs,
    }

    /// The exact typed struct the declared arg list must yield, field by field.
    #[test]
    fn parses_workflow_run_authority_tuple() {
        let parsed = Harness::parse_from([
            "hylla-workflow-run",
            "wf1",
            "--artifact-id",
            "a",
            "--branch",
            "main",
            "--snapshot",
            "1",
            "--capability",
            "cap-token",
            "--hook-seed",
            "42",
        ]);
        assert_eq!(parsed.args.workflow_id, "wf1");
        assert_eq!(parsed.args.artifact_id, "a");
        assert_eq!(parsed.args.branch, "main");
        assert_eq!(parsed.args.snapshot, 1);
        assert_eq!(parsed.args.capability, "cap-token");
        assert_eq!(parsed.args.hook_seed, 42);
    }

    /// GUARD: the replay seed has NO default. A compiled seed would pin every run
    /// on this install to one replay identity, so its absence must be a typed
    /// refusal exactly as an absent `--capability` is.
    #[test]
    fn missing_hook_seed_is_rejected_not_defaulted() {
        let err = Harness::try_parse_from([
            "hylla-workflow-run",
            "wf1",
            "--artifact-id",
            "a",
            "--branch",
            "main",
            "--snapshot",
            "1",
            "--capability",
            "cap-token",
        ])
        .expect_err("absent --hook-seed must be rejected");
        assert_eq!(err.kind(), clap::error::ErrorKind::MissingRequiredArgument);
    }

    /// An empty `--branch` is a typed clap rejection, NOT a silent default to
    /// `main` (HYLLA.md §1 mandatory non-empty `ArtifactRef` pair).
    #[test]
    fn empty_branch_is_rejected_not_defaulted() {
        let err = Harness::try_parse_from([
            "hylla-workflow-run",
            "wf1",
            "--artifact-id",
            "a",
            "--branch",
            "",
            "--snapshot",
            "1",
            "--capability",
            "cap-token",
            "--hook-seed",
            "0",
        ])
        .expect_err("empty --branch must be rejected");
        // clap 4.6 `NonEmptyStringValueParser` → `Error::empty_value` →
        // `invalid_value` → `ErrorKind::InvalidValue` (clap_builder-4.6.5
        // value_parser.rs:1986, error/mod.rs:434+461).
        assert_eq!(err.kind(), clap::error::ErrorKind::InvalidValue);
    }

    /// Admission admits only on a presented capability: omitting
    /// `--capability` is a typed clap refusal, never an unauthorized run.
    #[test]
    fn missing_capability_is_rejected() {
        let err = Harness::try_parse_from([
            "hylla-workflow-run",
            "wf1",
            "--artifact-id",
            "a",
            "--branch",
            "dev",
            "--snapshot",
            "7",
            // Supplied so `--capability` is the ONLY absent required arg and the
            // refusal is attributable to it.
            "--hook-seed",
            "0",
        ])
        .expect_err("absent --capability must be rejected");
        assert_eq!(err.kind(), clap::error::ErrorKind::MissingRequiredArgument);
    }

    /// An empty `--capability` is a typed refusal, not an accepted value — a
    /// required flag that accepts `""` is required in name only.
    #[test]
    fn empty_capability_is_rejected() {
        let err = Harness::try_parse_from([
            "hylla-workflow-run",
            "wf1",
            "--artifact-id",
            "a",
            "--branch",
            "dev",
            "--snapshot",
            "7",
            "--capability",
            "",
            "--hook-seed",
            "0",
        ])
        .expect_err("empty --capability must be rejected");
        assert_eq!(err.kind(), clap::error::ErrorKind::InvalidValue);
    }

    /// The JSON report carries what the run produced: its output when it completed, and null
    /// with the error text when it failed, even when the engine handed back a partial value.
    #[test]
    fn the_report_carries_the_output_of_a_completed_run_and_null_for_a_failed_one() {
        let drive = |status, output, error: Option<&str>| hylla_workflow::RunReport {
            run_id: "wr-1".to_owned(),
            status,
            output,
            content_hash: "0123456789abcdef".to_owned(),
            error: error.map(str::to_owned),
            suspended: None,
        };
        let produced = serde_json::json!({ "a": { "summary": "seven" } });
        let completed = WorkflowRunReport::from_drive(
            "wf1".to_owned(),
            "nightly".to_owned(),
            1,
            drive(RunStatus::Completed, produced.clone(), None),
        );
        let json = serde_json::to_value(&completed).expect("serialize");
        assert_eq!(json["output"], produced);
        assert_eq!(json["error"], serde_json::Value::Null);

        let failed = WorkflowRunReport::from_drive(
            "wf1".to_owned(),
            "nightly".to_owned(),
            1,
            drive(
                RunStatus::Failed,
                serde_json::json!({ "partial": true }),
                Some("step a failed: boom"),
            ),
        );
        let json = serde_json::to_value(&failed).expect("serialize");
        assert!(
            json.as_object().expect("an object").contains_key("output"),
            "the key is present, never dropped: {json}"
        );
        assert_eq!(json["output"], serde_json::Value::Null);
        assert_eq!(json["error"], "step a failed: boom");
        assert_eq!(json["status"], "failed");
    }

    /// clap tree well-formedness for the fragment (mirrors `cmd::mod`'s
    /// `debug_assert` proof) — catches a malformed derive before dispatch.
    #[test]
    fn arg_fragment_is_well_formed() {
        use clap::CommandFactory;
        Harness::command().debug_assert();
    }
}
