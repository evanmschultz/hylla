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
use camino::Utf8Path;
use clap::Args;
use clap::builder::NonEmptyStringValueParser;
use hylla_audit::AuditDb;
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
    CancelToken, EventEmitter, RetryPolicy, RunStatus, SuspendedGate, WorkflowDefinition,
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
    /// Failure detail when the disposition is `failed`. Reported rather than
    /// dropped: a disposition whose reason is invisible is a silent cap.
    pub error: Option<String>,
    /// The gate the run waits at when the disposition is `suspended`: without
    /// it the caller could not name the gate an answer resumes.
    pub suspended: Option<SuspendedGate>,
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
/// (`judge`, `fusion`, a user's own) lower to the five primitives there, so a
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
pub async fn run(
    config_path: Option<&Utf8Path>,
    args: WorkflowArgs,
) -> anyhow::Result<WorkflowRunReport> {
    let artifact = ArtifactRef::new(args.artifact_id, args.branch)
        .context("construct ArtifactRef from --artifact-id/--branch")?;
    let id = args.workflow_id;
    let dirs = common::resolve_dirs(config_path)?;
    // First, so a split corpus spends no grant and mints no state.
    hylla_runtime::serve_binding::refuse_corpus_override(&dirs)?;
    let audit_path = dirs.audit_db().path;
    let audit = AuditDb::open(&audit_path)
        .await
        .with_context(|| format!("open audit db at {audit_path}"))?;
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

    let db = common::open_settings_db(config_path).await?;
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
    let name = admitted.definition().name.clone();
    let schema_version = admitted.definition().schema_version;

    let cascade = common::build_cascade(config_path)?;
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
    let serve_cascade = common::build_cascade_with_settings(config_path).await?;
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

    Ok(WorkflowRunReport {
        workflow_id: id,
        name,
        schema_version,
        run_id: driven.run_id,
        status: driven.status,
        error: driven.error,
        suspended: driven.suspended,
    })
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

#[cfg(test)]
mod tests {
    use clap::Parser;
    use hylla_runtime::admission::{AdmissionError, mint_and_record_root};
    use hylla_settings::{ProfileName, SettingsDb};
    use hylla_workflow::{
        DEFINITION_SCHEMA_VERSION, Graph, Inputs, Node, PromptKey, WorkflowPersistError,
    };

    /// The prompt group the fixture step declares its key under.
    const PROMPT_GROUP: &str = "wf-admit-prompts";

    /// Declares the fixture step's prompt body, so the run leg's render passes and a
    /// refusal is attributable to what the test tampers with.
    async fn declare_prompt(settings: &SettingsDb) {
        let group = ProfileName::parse(PROMPT_GROUP).expect("well-formed group");
        settings.group_create(&group).await.expect("create group");
        settings
            .prompt_upsert(&[], &group, "enrichment", "summarize", "Summarize.\n")
            .await
            .expect("persist body");
    }

    /// Declares a route for the fixture step's kind over two `/bin/sh` stubs — a
    /// harness that exits cleanly and an upstream that answers the probe with the
    /// sealed enrichment ceiling's tools — so a run that got past admission and the
    /// read gates completes, and a refusal is attributable to what the test
    /// tampers with rather than to a kind with nothing to spawn through.
    async fn declare_route(dir: &std::path::Path, settings: &SettingsDb) {
        declare_route_recording(dir, settings, None).await;
    }

    /// [`declare_route`], plus a `marker` the harness stub TOUCHES when it runs:
    /// the only difference between a run that spawned an agent and one that
    /// resolved a declaration and stopped short is whether the program executed.
    async fn declare_route_recording(
        dir: &std::path::Path,
        settings: &SettingsDb,
        marker: Option<&std::path::Path>,
    ) {
        let record = marker.map_or_else(String::new, |path| {
            format!(
                "printf 'spawned\\n' > {:?}\n",
                path.to_str().expect("utf8 marker path")
            )
        });
        let harness = stub_script(dir, "harness.sh", format!("{record}printf 'done\\n'\n"));
        let upstream = stub_upstream(dir);
        vouch_the_stub_in_the_shipped_floors(settings, &harness).await;

        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed the shipped profiles");
        let mut profile = settings
            .harness_get("claude")
            .await
            .expect("read a shipped profile")
            .expect("the claude default ships");
        profile.name = "wf-admit-stub".to_owned();
        profile.argv = vec![
            harness,
            format!("--model={}", hylla_settings::MODEL_PLACEHOLDER),
        ];
        profile.output_mode = hylla_settings::OutputMode::Text;
        profile.mcp_seed = Some(serde_json::json!({"mcpServers": {}}));
        profile.api_auth_mode = hylla_settings::ApiAuthMode::Subscription;
        profile.api_key_env_var = None;
        profile.api_base_url = None;
        settings
            .harness_upsert(&profile)
            .await
            .expect("declare the stub profile");
        settings
            .routes_set(&hylla_settings::AgentRouteRow {
                agent_type: "enrichment".to_owned(),
                kind: "claude".to_owned(),
                profile_name: profile.name.clone(),
                model: "declared-model".to_owned(),
                base_policy_ref: "enrichment".to_owned(),
                upstream_command: upstream,
                upstream_args: Vec::new(),
                upstream_env_names: Vec::new(),
                updated_at: profile.updated_at,
                deny_set_ref: Some("claude-default".to_owned()),
                effort: None,
            })
            .await
            .expect("declare the route");
    }

    /// Writes an executable `/bin/sh` stub under `dir` and returns its path.
    fn stub_script(dir: &std::path::Path, name: &str, body: String) -> String {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}")).expect("write stub");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .expect("make stub executable");
        path.to_str().expect("utf8 tempdir").to_owned()
    }

    /// Overrides the shipped claude floors with rows that also vouch the harness stub
    /// `program` this probe runs instead of a real `claude` — everything else stays the policy
    /// the product stamps.
    async fn vouch_the_stub_in_the_shipped_floors(settings: &SettingsDb, program: &str) {
        for floor in ["claude-default", "claude-summary"] {
            let shipped = settings
                .deny_set(floor)
                .await
                .expect("read a shipped floor")
                .expect("the floor ships")
                .deny_set;
            settings
                .deny_set_set(
                    floor,
                    &hylla_test_support::vouching_the_stub(
                        &serde_json::to_value(&shipped).expect("floor serializes"),
                        program,
                    )
                    .to_string(),
                )
                .await
                .expect("declare the vouched floor");
        }
    }

    /// An upstream stub answering the probe with the enrichment tools. Returns its path.
    ///
    /// The stub also answers the one-node drive Hylla runs itself: the FIRST claim on the ready
    /// feed offers one node, every later read offers none, and that node's context carries a
    /// prompt — so a run spawns exactly one agent and then finds the frontier empty.
    fn stub_upstream(dir: &std::path::Path) -> String {
        let triple = serde_json::json!({
            "type": "object",
            "properties": {
                "artifact_id": {"type": "string"},
                "branch": {"type": "string"},
                "version_pin": {"type": "string"}
            },
            "required": ["artifact_id", "branch", "version_pin"]
        });
        let mut tools: Vec<serde_json::Value> = [
            "hylla_enrichment_context",
            "hylla_enrichment_ready",
            "hylla_search",
            "hylla_node_full",
        ]
        .into_iter()
        .map(|name| serde_json::json!({"name": name, "inputSchema": triple}))
        .collect();
        tools.push(serde_json::json!({
            "name": "hylla_submit_summary",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "artifact_id": {"type": "string"},
                    "branch": {"type": "string"},
                    "node_id": {"type": ["string", "null"]},
                    "caller_id": {"type": ["string", "null"]},
                    "items": {"type": "array"}
                },
                "required": ["artifact_id", "branch", "items"]
            }
        }));
        let initialize = serde_json::json!({"jsonrpc": "2.0", "id": 1, "result": {
            "protocolVersion": "2025-11-25", "capabilities": {},
            "serverInfo": {"name": "stub", "version": "0.0.0"}}});
        let listing = serde_json::json!({"jsonrpc": "2.0", "id": 2, "result": {"tools": tools}});
        let answer = |content: serde_json::Value| {
            serde_json::json!({"jsonrpc": "2.0", "id": 9, "result": {
                "content": [], "structuredContent": content}})
        };
        let one_unit =
            answer(serde_json::json!({"units": [{"node_ids": ["stub::node"], "level": 0}]}));
        let no_units = answer(serde_json::json!({"units": []}));
        let context =
            answer(serde_json::json!({"node_id": "stub::node", "prompt": "summarise it"}));
        let offered = dir.join("stub-offered");
        let offered = offered.to_str().expect("utf8 tempdir");
        stub_script(
            dir,
            "upstream.sh",
            format!(
                "while IFS= read -r line; do\n\
                 case \"$line\" in\n\
                 *'\"method\":\"initialize\"'*) printf '%s\\n' '{initialize}' ;;\n\
                 *'\"method\":\"tools/list\"'*) printf '%s\\n' '{listing}' ;;\n\
                 *'hylla_enrichment_context'*) printf '%s\\n' '{context}' ;;\n\
                 *'\"claim\"'*) if [ -e {offered:?} ]; then printf '%s\\n' '{no_units}'; \
                 else : > {offered:?}; printf '%s\\n' '{one_unit}'; fi ;;\n\
                 *'hylla_enrichment_ready'*) printf '%s\\n' '{no_units}' ;;\n\
                 esac\n\
                 done\n"
            ),
        )
    }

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

    /// clap tree well-formedness for the fragment (mirrors `cmd::mod`'s
    /// `debug_assert` proof) — catches a malformed derive before dispatch.
    #[test]
    fn arg_fragment_is_well_formed() {
        use clap::CommandFactory;
        Harness::command().debug_assert();
    }

    /// The scope the mint grants and the run requests. Deliberately implausible
    /// as a compiled default — no `main`, no `1` — so an admission that passed
    /// on an invented tuple could not masquerade as one that compared the
    /// stored grant.
    const WF_ID: &str = "wf-admit-c41d";
    const ARTIFACT: &str = "github.com/hylla/never-a-default-artifact";
    const BRANCH: &str = "operator/typed-this-branch-3b90";
    const SNAPSHOT: i64 = 271_828_182;

    /// Pins `data_dir` into the sandbox so neither db lands in the platform
    /// app_data_dir.
    fn pinned_config(dir: &std::path::Path) -> camino::Utf8PathBuf {
        assert!(
            std::env::var_os("HYLLA_DATA_DIR").is_none(),
            "HYLLA_DATA_DIR must be unset for this test to be hermetic"
        );
        let path = camino::Utf8PathBuf::from_path_buf(dir.join("hylla.toml")).unwrap();
        std::fs::write(
            &path,
            format!("data_dir = {:?}\n", dir.join("state").to_str().unwrap()),
        )
        .unwrap();
        path
    }

    /// Every link of the chain rendered `Display` and `Debug`, to exhaustion.
    ///
    /// A read of only the top-level error is blind to a value carried in a
    /// `source()`, and a wrapped store error is exactly where one would sit.
    /// `anyhow::Error::chain` IS that exhaustive walk, so this borrows it
    /// rather than hand-rolling a rival one.
    fn rendered_chain(err: &anyhow::Error) -> String {
        let mut rendered = format!("{err} {err:#} {err:?} {err:#?}");
        for link in err.chain() {
            rendered.push_str(&format!(" {link} {link:?}"));
        }
        rendered
    }

    /// A declaration that passes every write gate, so a later refusal is
    /// attributable to the tampering alone and not to a fixture that never
    /// validated.
    fn declared(id: &str, name: &str) -> WorkflowDefinition {
        WorkflowDefinition {
            id: id.to_owned(),
            name: name.to_owned(),
            schema_version: DEFINITION_SCHEMA_VERSION,
            subscriptions: Vec::new(),
            hook_kinds: Vec::new(),
            graph: Graph {
                nodes: vec![Node::Agent {
                    id: "a".into(),
                    agent_type: "enrichment".into(),
                    prompt: PromptKey::new(PROMPT_GROUP, "enrichment", "summarize"),
                    inputs: Inputs::new(),
                    gate: None,
                    for_each: None,
                }],
                edges: vec![],
            },
        }
    }

    fn args(capability: &str) -> WorkflowArgs {
        WorkflowArgs {
            workflow_id: WF_ID.to_owned(),
            artifact_id: ARTIFACT.to_owned(),
            branch: BRANCH.to_owned(),
            snapshot: SNAPSHOT,
            capability: capability.to_owned(),
            hook_seed: 0xd6_2c_9a_11,
        }
    }

    /// THE ORACLE. A capability nobody minted is REFUSED with the typed
    /// [`AdmissionError`], and the token appears nowhere in the refusal it
    /// provokes.
    ///
    /// The POSITIVE CONTROL shares the sandbox, the audit db and the settings
    /// row: a guard that refused every request would satisfy the refusal arm
    /// and fail here, and a handler that admitted nothing at all would satisfy
    /// the control and fail the refusal.
    #[tokio::test]
    async fn workflow_run_refuses_an_unadmitted_capability_and_admits_the_minted_one() {
        let dir = tempfile::tempdir().unwrap();
        let config = pinned_config(dir.path());
        let state = dir.path().join("state");
        std::fs::create_dir_all(&state).unwrap();

        let settings_path =
            camino::Utf8PathBuf::from_path_buf(state.join("settings.db")).expect("utf8 path");
        let settings = SettingsDb::open(&settings_path)
            .await
            .expect("open the real settings.db");
        declared(WF_ID, "Declared")
            .persist(&settings)
            .await
            .expect("declare the workflow");
        declare_prompt(&settings).await;
        declare_route(dir.path(), &settings).await;
        drop(settings);

        let audit = AuditDb::open(state.join("audit.db").to_str().unwrap())
            .await
            .expect("open the real audit.db");
        let minted = mint_and_record_root(&audit, WF_ID, WF_ID, ARTIFACT, BRANCH, SNAPSHOT, 7)
            .await
            .expect("mint and record the grant this run is admitted under");
        drop(audit);

        let never_minted = "00000000-0000-4000-8000-000000000000";
        assert_ne!(never_minted, minted.token);

        let err = run(Some(&config), args(never_minted))
            .await
            .expect_err("a capability nobody minted must be refused");
        let admission = err
            .downcast_ref::<AdmissionError>()
            .expect("the typed AdmissionError survives the anyhow context");
        assert!(
            matches!(admission, AdmissionError::NotAdmitted),
            "the refusal names why: {admission:?}"
        );

        let rendered = rendered_chain(&err);
        // Non-vacuity: the chain really rendered, so the absence assertions
        // below are scanning text and not an empty string.
        assert!(rendered.contains(WF_ID), "real cause: {rendered}");
        assert!(
            !rendered.contains(never_minted),
            "the presented capability leaked: {rendered}"
        );
        assert!(
            !rendered.contains(&minted.token),
            "a minted capability leaked: {rendered}"
        );

        let report = run(Some(&config), args(&minted.token))
            .await
            .expect("the minted capability admits and the declaration resolves");
        assert_eq!(report.workflow_id, WF_ID);
        assert_eq!(report.name, "Declared");
        // The run id is the ADMITTED lineage's, read off the grant rather than
        // minted here — a run cannot execute under an identity nobody granted.
        assert_eq!(report.run_id, minted.record.workflow_run_id);
    }

    /// A run whose drive ends on an ENGINE error — here a predicate that throws after
    /// the agent ran — is audited over that agent, and the command still fails with
    /// the engine's own error.
    #[tokio::test]
    async fn a_run_that_ends_on_an_engine_error_is_audited_and_still_fails() {
        let dir = tempfile::tempdir().unwrap();
        let config = pinned_config(dir.path());
        let state = dir.path().join("state");
        std::fs::create_dir_all(&state).unwrap();

        let settings_path =
            camino::Utf8PathBuf::from_path_buf(state.join("settings.db")).expect("utf8 path");
        let settings = SettingsDb::open(&settings_path)
            .await
            .expect("open the real settings.db");
        let mut thrown = declared(WF_ID, "Thrown");
        let mut inputs = Inputs::new();
        inputs.insert(
            "answer".to_owned(),
            hylla_workflow::Selector {
                step: "a".to_owned(),
                field: None,
            },
        );
        let empty = || Graph {
            nodes: Vec::new(),
            edges: Vec::new(),
        };
        thrown.graph.nodes.push(Node::Conditional {
            id: "check".to_owned(),
            inputs,
            arms: vec![
                hylla_workflow::Arm {
                    predicate: Some("(() => { throw new Error('bad answer'); })()".to_owned()),
                    hook_kind: None,
                    body: empty(),
                },
                hylla_workflow::Arm {
                    predicate: None,
                    hook_kind: None,
                    body: empty(),
                },
            ],
        });
        thrown.graph.edges.push(hylla_workflow::Edge {
            from: "a".to_owned(),
            to: "check".to_owned(),
        });
        thrown
            .persist(&settings)
            .await
            .expect("declare the workflow");
        declare_prompt(&settings).await;
        declare_route(dir.path(), &settings).await;
        drop(settings);

        let audit = AuditDb::open(state.join("audit.db").to_str().unwrap())
            .await
            .expect("open the real audit.db");
        let minted = mint_and_record_root(&audit, WF_ID, WF_ID, ARTIFACT, BRANCH, SNAPSHOT, 7)
            .await
            .expect("mint the grant");
        drop(audit);

        let err = run(Some(&config), args(&minted.token))
            .await
            .expect_err("the predicate throws");
        assert!(
            matches!(
                err.downcast_ref::<hylla_runtime::RuntimeError>(),
                Some(hylla_runtime::RuntimeError::Engine(
                    hylla_workflow::EngineError::ConditionalHook { .. }
                ))
            ),
            "the engine's own error surfaces: {}",
            rendered_chain(&err)
        );

        let audit = AuditDb::open(state.join("audit.db").to_str().unwrap())
            .await
            .expect("reopen the real audit.db");
        let run_id = &minted.record.workflow_run_id;
        let spawned: Vec<String> = audit
            .runs_by_workflow_run(run_id, None)
            .await
            .expect("the run's agents")
            .items
            .into_iter()
            .map(|a| a.agent_id)
            .collect();
        assert_eq!(spawned.len(), 1, "the one agent before the throw ran");
        let row = audit
            .workflow_audit(run_id)
            .await
            .expect("read")
            .expect("the run that ended on an engine error was audited");
        let recorded: hylla_workflow::AuditReport =
            serde_json::from_str(&row.report_json).expect("the report decodes");
        let audited: Vec<String> = recorded
            .contributions
            .into_iter()
            .map(|c| c.agent_id)
            .collect();
        assert_eq!(audited, spawned);
    }

    /// THE ORACLE FOR THE ENRICHMENT ENTRY POINT: on a FRESH install, with no
    /// definition anyone authored, `hylla workflow run enrich` resolves the
    /// SHIPPED definition, renders its shipped prompt, compiles the enrichment
    /// authority overlay at the admitted scope, and SPAWNS the declared agent.
    ///
    /// Nothing here persists a definition or a prompt — that is the whole
    /// property. The only declaration is a user ROUTE over a stub harness, which
    /// the shipped route must never overwrite.
    ///
    /// THE MARKER IS THE DISCRIMINATOR. A report naming a status is satisfied by
    /// a run that resolved a declaration and spawned nothing; the marker exists
    /// only if the declared program actually executed. And reaching the spawn at
    /// all means `compile_authority_overlay` and `verify_authority_pins` both
    /// accepted the pins minted from the ADMITTED scope, so a run whose agent
    /// was pinned to some other artifact or branch could not have got here.
    #[tokio::test]
    async fn a_fresh_install_runs_the_shipped_enrichment_definition_by_name() {
        const ENRICH_ID: &str = "enrich";

        let dir = tempfile::tempdir().unwrap();
        let config = pinned_config(dir.path());
        let state = dir.path().join("state");
        std::fs::create_dir_all(&state).unwrap();
        let marker = dir.path().join("agent-ran");

        let settings_path =
            camino::Utf8PathBuf::from_path_buf(state.join("settings.db")).expect("utf8 path");
        let settings = SettingsDb::open(&settings_path)
            .await
            .expect("open the real settings.db");
        assert!(
            settings
                .workflow_get(ENRICH_ID)
                .await
                .expect("read")
                .is_none(),
            "nothing may declare the enrichment workflow before the run seeds it"
        );
        declare_route_recording(dir.path(), &settings, Some(&marker)).await;
        drop(settings);

        let audit = AuditDb::open(state.join("audit.db").to_str().unwrap())
            .await
            .expect("open the real audit.db");
        let minted =
            mint_and_record_root(&audit, ENRICH_ID, ENRICH_ID, ARTIFACT, BRANCH, SNAPSHOT, 7)
                .await
                .expect("mint the grant this run is admitted under");
        drop(audit);

        let report = run(
            Some(&config),
            WorkflowArgs {
                workflow_id: ENRICH_ID.to_owned(),
                ..args(&minted.token)
            },
        )
        .await
        .expect("the shipped enrichment definition resolves and drives");

        assert_eq!(report.workflow_id, ENRICH_ID);
        assert_eq!(report.run_id, minted.record.workflow_run_id);
        assert_eq!(
            report.status,
            RunStatus::Completed,
            "the enrichment run did not complete: {:?}",
            report.error
        );
        assert!(
            marker.exists(),
            "no agent was spawned — the entry point resolved a declaration and stopped short"
        );

        // The finished run is audited over the agents its fan-out spawned inside one step —
        // agents the run's event log never names one by one.
        let audit = AuditDb::open(state.join("audit.db").to_str().unwrap())
            .await
            .expect("reopen the real audit.db");
        let agents = audit
            .runs_by_workflow_run(&report.run_id, None)
            .await
            .expect("the run's agents")
            .items;
        assert!(!agents.is_empty(), "the fan-out's agents name their run");
        let row = audit
            .workflow_audit(&report.run_id)
            .await
            .expect("read")
            .expect("the finished run was audited");
        assert_eq!(row.workflow_id, ENRICH_ID);
        let recorded: hylla_workflow::AuditReport =
            serde_json::from_str(&row.report_json).expect("the report decodes");
        let mut audited: Vec<&str> = recorded
            .contributions
            .iter()
            .map(|c| c.agent_id.as_str())
            .collect();
        let mut spawned: Vec<&str> = agents.iter().map(|a| a.agent_id.as_str()).collect();
        audited.sort_unstable();
        spawned.sort_unstable();
        spawned.dedup();
        assert_eq!(
            audited, spawned,
            "one contribution per agent the fan-out spawned, however many times"
        );
        let produced: i64 = agents
            .iter()
            .map(|a| a.output_bytes.expect("a promoted agent records its bytes"))
            .sum();
        recorded
            .validate_partition(
                spawned.len(),
                u64::try_from(produced).expect("non-negative"),
            )
            .expect("the recorded report is a partition over the run's agents");
    }

    /// THE ORACLE FOR THE SHIPPED ROUTE: on a fresh install nobody declares a
    /// route, and `hylla workflow run enrich` still spawns — through the SEEDED
    /// `enrichment` route and the SEEDED `claude` profile — with the route's
    /// declared model in the harness argv, and the audit row names that same
    /// model.
    ///
    /// Only the two PROGRAM PATHS are edited, as a user pointing the defaults at
    /// their own binaries would: the profile's `argv[0]` becomes a recorder that
    /// writes every argument it receives, and the route's upstream becomes a
    /// probe stub. The route's model, policy refs and the profile's placed
    /// `--model={model}` stay exactly as shipped; the shipped deny floor only
    /// gains a vouch for the recorder's path.
    ///
    /// Red without the change: no seeded route means `UnroutedStep`; a profile
    /// argv the model never reaches means the recorded argv lacks it.
    #[tokio::test]
    async fn a_fresh_install_runs_enrich_through_the_seeded_route_with_its_model_in_argv() {
        const ENRICH_ID: &str = "enrich";

        let dir = tempfile::tempdir().unwrap();
        let config = pinned_config(dir.path());
        let state = dir.path().join("state");
        std::fs::create_dir_all(&state).unwrap();
        let argv_log = dir.path().join("argv.log");
        let recorder = stub_script(
            dir.path(),
            "claude-recorder.sh",
            format!(
                "for a in \"$@\"; do printf '%s\\n' \"$a\"; done > {:?}\n\
                 printf '%s\\n' '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"done\"}}'\n",
                argv_log.to_str().expect("utf8 log path")
            ),
        );
        let upstream = stub_upstream(dir.path());

        let settings_path =
            camino::Utf8PathBuf::from_path_buf(state.join("settings.db")).expect("utf8 path");
        let settings = SettingsDb::open(&settings_path)
            .await
            .expect("open the real settings.db");
        vouch_the_stub_in_the_shipped_floors(&settings, &recorder).await;
        assert!(
            settings
                .routes_get("enrichment")
                .await
                .expect("read")
                .is_none(),
            "a fresh install declares no route before the defaults are seeded"
        );
        settings
            .seed_default_agent_routes()
            .await
            .expect("seed the shipped routes");
        let shipped = settings
            .routes_get("enrichment")
            .await
            .expect("read")
            .expect("the enrichment route ships");
        let mut profile = settings
            .harness_get(&shipped.profile_name)
            .await
            .expect("read")
            .expect("the route's profile ships");
        assert!(
            profile
                .argv
                .iter()
                .any(|a| a.contains(hylla_settings::MODEL_PLACEHOLDER)),
            "the shipped profile must place the model: {:?}",
            profile.argv
        );
        profile.argv[0] = recorder;
        settings
            .harness_upsert(&profile)
            .await
            .expect("repoint argv[0]");
        let mut route = shipped.clone();
        route.upstream_command = upstream;
        route.upstream_args = Vec::new();
        settings
            .routes_set(&route)
            .await
            .expect("repoint the upstream");
        drop(settings);

        let audit = AuditDb::open(state.join("audit.db").to_str().unwrap())
            .await
            .expect("open the real audit.db");
        let minted =
            mint_and_record_root(&audit, ENRICH_ID, ENRICH_ID, ARTIFACT, BRANCH, SNAPSHOT, 7)
                .await
                .expect("mint the grant this run is admitted under");
        drop(audit);

        let report = run(
            Some(&config),
            WorkflowArgs {
                workflow_id: ENRICH_ID.to_owned(),
                ..args(&minted.token)
            },
        )
        .await
        .expect("the shipped route resolves and drives");
        assert_eq!(
            report.status,
            RunStatus::Completed,
            "the enrichment run did not complete: {:?}",
            report.error
        );

        let recorded = std::fs::read_to_string(&argv_log).expect("the harness recorded its argv");
        let recorded: Vec<&str> = recorded.lines().collect();
        let placed = format!("--model={}", shipped.model);
        assert!(
            recorded.contains(&placed.as_str()),
            "the route's model must reach argv as {placed}: {recorded:?}"
        );
        assert!(
            !recorded
                .iter()
                .any(|a| a.contains(hylla_settings::MODEL_PLACEHOLDER)),
            "an unsubstituted placeholder reached the harness: {recorded:?}"
        );

        let audit = AuditDb::open(state.join("audit.db").to_str().unwrap())
            .await
            .expect("reopen audit.db");
        // Audit rows key on the workflow DEFINITION id.
        let runs = audit
            .runs_by_workflow(ENRICH_ID, None)
            .await
            .expect("read audit runs")
            .items;
        assert_eq!(runs.len(), 1, "exactly one agent run is audited: {runs:?}");
        assert_eq!(
            runs[0].model, shipped.model,
            "the audit row must name the model the harness ran"
        );
    }

    /// THE ORACLE FOR THE ENTRY POINT'S OWN SEED: on a settings.db nothing has
    /// written to, `workflow run` seeds the shipped route ITSELF, its upstream the
    /// `{hylla}` placeholder the running binary fills in.
    ///
    /// Then, with only the seeded route's upstream repointed at a stub (this unit
    /// test's own binary serves no MCP), the bare `claude` harness is found
    /// through the `PATH` the shipped profile passes. The harness stub records its environment, so the pass-through is
    /// proved at the child: `PATH` and `HOME` arrive with the spawning process's
    /// values, and `ANTHROPIC_API_KEY`, set here and declared nowhere, does not.
    #[tokio::test]
    async fn a_fresh_db_run_seeds_its_own_route_and_spawns_through_the_passed_path() {
        const ENRICH_ID: &str = "enrich";

        let dir = tempfile::tempdir().unwrap();
        let config = pinned_config(dir.path());
        let state = dir.path().join("state");
        std::fs::create_dir_all(&state).unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let home = dir.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let env_log = dir.path().join("env.log");
        stub_script(
            &bin,
            "claude",
            format!(
                "env > {:?}\n\
                 printf '%s\\n' '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"done\"}}'\n",
                env_log.to_str().expect("utf8 log path")
            ),
        );
        let upstream = stub_upstream(dir.path());
        let on_path = bin.join("hylla");
        std::fs::rename(&upstream, &on_path).expect("put the upstream stub on PATH");

        let path = format!(
            "{}:{}",
            bin.to_str().expect("utf8 bin"),
            std::env::var("PATH").expect("the test process has a PATH")
        );
        // SAFETY: nextest runs each test in its own process, so no other test observes this.
        unsafe {
            std::env::set_var("PATH", &path);
            std::env::set_var("HOME", &home);
            std::env::set_var("ANTHROPIC_API_KEY", "undeclared-must-not-pass");
        }

        let mint = |run_id: &'static str, workflow_id: &'static str| {
            let audit_path = state.join("audit.db");
            async move {
                let audit = AuditDb::open(audit_path.to_str().unwrap())
                    .await
                    .expect("open the real audit.db");
                mint_and_record_root(&audit, run_id, workflow_id, ARTIFACT, BRANCH, SNAPSHOT, 7)
                    .await
                    .expect("mint the grant this run is admitted under")
                    .token
            }
        };

        // Admitted, seeded, then refused before any probe: nothing is spawned.
        const UNDECLARED: &str = "no-such-workflow";
        let err = run(
            Some(&config),
            WorkflowArgs {
                workflow_id: UNDECLARED.to_owned(),
                ..args(&mint("seed-only", UNDECLARED).await)
            },
        )
        .await
        .expect_err("no workflow is declared under that id");
        assert!(format!("{err:#}").contains(UNDECLARED), "{err:#}");

        let settings_path =
            camino::Utf8PathBuf::from_path_buf(state.join("settings.db")).expect("utf8 path");
        let settings = SettingsDb::open(&settings_path).await.expect("reopen");
        let mut route = settings
            .routes_get("enrichment")
            .await
            .expect("read")
            .expect("the run seeded the shipped route");
        assert_eq!(route.upstream_command, hylla_settings::HYLLA_PLACEHOLDER);
        route.upstream_command = on_path.to_str().expect("utf8 stub").to_owned();
        settings
            .routes_set(&route)
            .await
            .expect("repoint the upstream");
        drop(settings);

        let report = run(
            Some(&config),
            WorkflowArgs {
                workflow_id: ENRICH_ID.to_owned(),
                ..args(&mint(ENRICH_ID, ENRICH_ID).await)
            },
        )
        .await
        .expect("the seeded route probes and spawns through the passed PATH");
        assert_eq!(
            report.status,
            RunStatus::Completed,
            "the enrichment run did not complete: {:?}",
            report.error
        );

        let recorded = std::fs::read_to_string(&env_log).expect("the harness ran and recorded");
        let vars: Vec<&str> = recorded.lines().collect();
        assert!(
            vars.contains(&format!("PATH={path}").as_str()),
            "PATH must pass: {vars:?}"
        );
        assert!(
            vars.contains(&format!("HOME={}", home.display()).as_str()),
            "HOME must pass: {vars:?}"
        );
        assert!(
            !vars.iter().any(|v| v.starts_with("ANTHROPIC_API_KEY=")),
            "an undeclared variable reached the harness: {vars:?}"
        );

        let settings_path =
            camino::Utf8PathBuf::from_path_buf(state.join("settings.db")).expect("utf8 path");
        let settings = SettingsDb::open(&settings_path).await.expect("reopen");
        assert!(
            settings
                .routes_get("enrichment")
                .await
                .expect("read")
                .is_some(),
            "the run seeded the shipped route"
        );
    }

    /// LIVE TIER, opt-in: the seeded route and profile, unedited except for the
    /// probe upstream, drive a REAL `claude` — found through the passed `PATH`,
    /// logged in under the passed `HOME` — on its subscription login. Opt in
    /// with `HYLLA_TEST_HARNESS=1` and `ANTHROPIC_API_KEY` UNSET — a set key
    /// would bill the API rather than prove the subscription default. Not opted
    /// in is a named SKIP printed to stderr, never a pass.
    #[tokio::test]
    #[ignore = "spawns real `claude` on subscription auth; set HYLLA_TEST_HARNESS=1, unset ANTHROPIC_API_KEY, run with --run-ignored"]
    async fn live_seeded_enrichment_route_runs_real_claude_on_subscription() {
        const ENRICH_ID: &str = "enrich";
        if std::env::var("HYLLA_TEST_HARNESS").as_deref() != Ok("1") {
            eprintln!("SKIP live_seeded_enrichment_route: HYLLA_TEST_HARNESS!=1");
            return;
        }
        assert!(
            std::env::var_os("ANTHROPIC_API_KEY").is_none(),
            "unset ANTHROPIC_API_KEY: this tier proves the subscription default"
        );
        assert!(
            std::env::var_os("PATH").is_some_and(|paths| {
                std::env::split_paths(&paths).any(|p| p.join("claude").is_file())
            }),
            "HYLLA_TEST_HARNESS=1 but no `claude` on PATH"
        );

        let dir = tempfile::tempdir().unwrap();
        let config = pinned_config(dir.path());
        let state = dir.path().join("state");
        std::fs::create_dir_all(&state).unwrap();
        let upstream = stub_upstream(dir.path());

        let settings_path =
            camino::Utf8PathBuf::from_path_buf(state.join("settings.db")).expect("utf8 path");
        let settings = SettingsDb::open(&settings_path).await.expect("open");
        settings.seed_default_agent_routes().await.expect("seed");
        let shipped = settings
            .routes_get("enrichment")
            .await
            .expect("read")
            .expect("the enrichment route ships");
        let mut route = shipped.clone();
        route.upstream_command = upstream;
        route.upstream_args = Vec::new();
        settings
            .routes_set(&route)
            .await
            .expect("repoint the upstream");
        drop(settings);

        let audit = AuditDb::open(state.join("audit.db").to_str().unwrap())
            .await
            .expect("open audit.db");
        let minted =
            mint_and_record_root(&audit, ENRICH_ID, ENRICH_ID, ARTIFACT, BRANCH, SNAPSHOT, 7)
                .await
                .expect("mint");
        drop(audit);

        let report = run(
            Some(&config),
            WorkflowArgs {
                workflow_id: ENRICH_ID.to_owned(),
                ..args(&minted.token)
            },
        )
        .await
        .expect("the seeded route resolves and drives a real claude");
        assert_eq!(
            report.status,
            RunStatus::Completed,
            "real claude run did not complete: {:?}",
            report.error
        );
    }

    /// THE ORACLE for THIS host's composite resolution source: `hylla workflow run`
    /// resolves a declaration's composite reference against the ROWS in
    /// `settings.db`, so a composite NOBODY COMPILED runs, and DELETING it refuses.
    ///
    /// `triage` is not a shipped asset, so the accept arm cannot pass against the
    /// shipped set; and the marker proves the composite's own step spawned rather
    /// than the command resolving something and stopping short. The deletion arm
    /// then rules out a host that resolves anything it is handed.
    #[tokio::test]
    async fn workflow_run_resolves_a_composite_from_its_settings_row() {
        const COMPOSITE: &str = "triage-never-shipped-8f30";

        let dir = tempfile::tempdir().unwrap();
        let config = pinned_config(dir.path());
        let state = dir.path().join("state");
        std::fs::create_dir_all(&state).unwrap();
        let marker = dir.path().join("composite-step-ran");

        let settings_path =
            camino::Utf8PathBuf::from_path_buf(state.join("settings.db")).expect("utf8 path");
        let settings = SettingsDb::open(&settings_path)
            .await
            .expect("open the real settings.db");
        declare_prompt(&settings).await;
        declare_route_recording(dir.path(), &settings, Some(&marker)).await;
        settings
            .composite_upsert(
                COMPOSITE,
                &serde_json::json!({
                    "name": COMPOSITE,
                    "schema_version": DEFINITION_SCHEMA_VERSION,
                    "body": {
                        "nodes": [ { "kind": "agent", "id": "score",
                                     "agent_type": "enrichment",
                                     "prompt": { "group": PROMPT_GROUP,
                                                 "node_type": "enrichment",
                                                 "action": "summarize" },
                                     "inputs": {} } ],
                        "edges": []
                    }
                }),
            )
            .await
            .expect("store the composite nobody compiled");
        settings
            .workflow_upsert(
                WF_ID,
                "Composite Declared",
                DEFINITION_SCHEMA_VERSION,
                &serde_json::json!({
                    "id": WF_ID,
                    "name": "Composite Declared",
                    "schema_version": DEFINITION_SCHEMA_VERSION,
                    "graph": {
                        "nodes": [ { "kind": "composite", "id": "review",
                                     "composite": COMPOSITE, "inputs": {} } ],
                        "edges": []
                    }
                }),
            )
            .await
            .expect("store the declaration verbatim");
        drop(settings);

        let audit = AuditDb::open(state.join("audit.db").to_str().unwrap())
            .await
            .expect("open the real audit.db");
        let minted = mint_and_record_root(&audit, WF_ID, WF_ID, ARTIFACT, BRANCH, SNAPSHOT, 7)
            .await
            .expect("mint the grant this run is admitted under");
        drop(audit);

        let report = run(Some(&config), args(&minted.token))
            .await
            .expect("a composite stored in settings.db must resolve");
        assert_eq!(
            report.status,
            RunStatus::Completed,
            "the composite run did not complete: {:?}",
            report.error
        );
        assert!(
            marker.exists(),
            "the composite's own step never spawned — resolution stopped short"
        );

        // The user DELETES the row: the command must refuse, naming the composite,
        // rather than falling back to any other vocabulary.
        let settings = SettingsDb::open(&settings_path)
            .await
            .expect("reopen settings.db");
        assert!(
            settings.composite_delete(COMPOSITE).await.expect("delete"),
            "the row must have existed to be deleted"
        );
        drop(settings);

        let err = run(Some(&config), args(&minted.token))
            .await
            .expect_err("a deleted composite must refuse the run");
        let persist = err
            .downcast_ref::<WorkflowPersistError>()
            .expect("the typed WorkflowPersistError survives the anyhow context");
        assert!(
            matches!(
                persist,
                WorkflowPersistError::Composite(
                    hylla_workflow::CompositeError::UnknownComposite { composite, .. }
                ) if composite == COMPOSITE
            ),
            "the refusal must name the composite: {persist:?}"
        );
    }

    /// THE ORACLE. A `workflow_defs` row whose stored body's `schema_version`
    /// disagrees with its indexed envelope column is REFUSED, and the typed
    /// [`WorkflowPersistError`] survives the `anyhow` context that carries it.
    ///
    /// The POSITIVE CONTROL runs FIRST, on the SAME db and the SAME capability:
    /// the untampered declaration resolves and reports its id. A resolution that
    /// refused every row would satisfy the refusal arm and fail the control, so
    /// only a gate that actually reads the envelope passes both.
    ///
    /// Only the ENVELOPE column is rewritten — the body is byte-identical to the
    /// one the control resolved — so the sole difference between the two arms is
    /// the disagreement itself.
    #[tokio::test]
    async fn workflow_run_refuses_a_row_whose_envelope_disagrees_with_its_body() {
        let dir = tempfile::tempdir().unwrap();
        let config = pinned_config(dir.path());
        let state = dir.path().join("state");
        std::fs::create_dir_all(&state).unwrap();
        let settings_path =
            camino::Utf8PathBuf::from_path_buf(state.join("settings.db")).expect("utf8 path");

        let settings = SettingsDb::open(&settings_path)
            .await
            .expect("open the real settings.db");
        declared(WF_ID, "Declared")
            .persist(&settings)
            .await
            .expect("declare the workflow through the write gates");
        declare_prompt(&settings).await;
        declare_route(dir.path(), &settings).await;
        drop(settings);

        let audit = AuditDb::open(state.join("audit.db").to_str().unwrap())
            .await
            .expect("open the real audit.db");
        let minted = mint_and_record_root(&audit, WF_ID, WF_ID, ARTIFACT, BRANCH, SNAPSHOT, 7)
            .await
            .expect("mint and record the grant both arms are admitted under");
        drop(audit);

        let report = run(Some(&config), args(&minted.token))
            .await
            .expect("CONTROL: the well-formed declaration resolves");
        assert_eq!(report.workflow_id, WF_ID);

        // Implausible as a real version, so an envelope read that happened to
        // agree could not be a coincidence.
        const TAMPERED_ENVELOPE_VERSION: i64 = 9_001;
        assert_ne!(TAMPERED_ENVELOPE_VERSION, DEFINITION_SCHEMA_VERSION);
        let body = serde_json::to_value(declared(WF_ID, "Declared")).expect("serialize the body");
        let settings = SettingsDb::open(&settings_path)
            .await
            .expect("reopen the real settings.db");
        settings
            .workflow_upsert(WF_ID, "Declared", TAMPERED_ENVELOPE_VERSION, &body)
            .await
            .expect("write the row whose envelope disagrees with its body");
        drop(settings);

        let err = run(Some(&config), args(&minted.token))
            .await
            .expect_err("a row whose envelope disagrees with its body must be refused");
        let cause = err
            .downcast_ref::<WorkflowPersistError>()
            .expect("the typed WorkflowPersistError survives the anyhow context");
        assert!(
            matches!(
                cause,
                WorkflowPersistError::EnvelopeMismatch {
                    field: "schema_version",
                    ..
                }
            ),
            "the refusal names why: {cause:?}"
        );
    }
}
