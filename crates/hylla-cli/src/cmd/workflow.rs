//! `hylla workflow run <workflow-id>` — ADMITS the presented capability against
//! the requested scope, resolves the DECLARED workflow definition named by
//! `workflow-id` out of `settings.db`, composes the spawner and the run over the
//! declarations the config cascade supplies, and DRIVES that run to a terminal
//! disposition.
//!
//! HARDCODE NOTHING (HYLLA.md §1, supreme): `workflow_id` NAMES a
//! user-declared definition; nothing about a workflow's shape — no route, no
//! fusion, no judge, no hook, no taxonomy — appears in this module, and every
//! resource bound, policy root and path comes off the cascade. A missing
//! declaration is a fail-loud error, NEVER a compiled-in default.
//!
//! The spawn-scoped half of the route table is supplied EMPTY here. Those six
//! fields — prompt text, agent identity, live tool schemas, credentials — have no
//! per-route source, so synthesizing them would spawn an agent under a
//! declaration nobody wrote. `resolve_route_table` therefore REFUSES by name for
//! every persisted route, which is loud rather than papered over.
//!
//! ADMISSION FIRST, before the settings read and before anything is composed: a
//! request nobody granted must not be able to prove a definition exists by which
//! error it gets back, nor touch state before its authority is checked.

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::Context;
use camino::Utf8Path;
use clap::Args;
use clap::builder::NonEmptyStringValueParser;
use hylla_audit::AuditDb;
use hylla_config::{resolve_policy_root, resolve_workflow_run_bounds};
use hylla_model::ArtifactRef;
use hylla_runtime::admission::admit;
use hylla_runtime::run::{
    RunComposition, SpawnerComposition, admit_run, resolve_spawner, run_admitted,
};
use hylla_workflow::{
    CancelToken, CompositeLibrary, EventEmitter, RetryPolicy, RunStatus, WorkflowDefinition,
};
use serde::Serialize;

use crate::cmd::common;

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
/// The route table's spawn-scoped half is supplied EMPTY (see the module doc), so
/// a persisted `agent_routes` row is a typed
/// [`hylla_runtime::RuntimeError::MissingSpawnInputs`] naming the key — the
/// refusal comes from `resolve_route_table`, not from a rule restated here.
///
/// EVERY resource bound, the policy-asset root, the run tree and the step-cache
/// root are RESOLVED from the cascade; this module picks none of them.
///
/// Resolution goes through [`WorkflowDefinition::load_declared`], never the raw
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
/// under `workflow_id`, an undeclared or invalid run bound / policy root, a
/// persisted route with no spawn inputs, or an engine fault that stopped the run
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
    let composites = CompositeLibrary::shipped().context("load the shipped composite assets")?;
    let definition = WorkflowDefinition::load_declared(&db, &id, &composites)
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
    let policy_root =
        resolve_policy_root(&cascade).context("resolve the declared lagom policy-asset root")?;

    let spawner = resolve_spawner(SpawnerComposition {
        settings: db.clone(),
        audit,
        policy_root: policy_root.path.into_std_path_buf(),
        run_root: dirs.agent_runs().path.into_string(),
        // EMPTY by design — see the module doc. Every persisted route refuses
        // by name rather than being completed with values nobody declared.
        spawn_inputs: HashMap::new(),
        spawn_concurrency: bound(&bounds.spawn_concurrency.value, "spawn_concurrency")?,
    })
    .await
    .context("resolve the declared agent routes into a spawner")?;

    let emitter = EventEmitter::new(
        db,
        bound(&bounds.emitter_capacity.value, "emitter_capacity")?,
    );
    let driven = run_admitted(
        &admitted,
        RunComposition {
            spawner,
            step_cache_root: dirs.step_cache().path.into_std_path_buf(),
            step_concurrency: bound(&bounds.step_concurrency.value, "step_concurrency")?,
            emitter: Arc::new(emitter),
            hook_seed: args.hook_seed,
            retry: RetryPolicy {
                max_retries: bounds.max_retries.value,
                base_backoff_ms: bounds.base_backoff_ms.value,
                max_backoff_ms: bounds.max_backoff_ms.value,
            },
        },
        CancelToken::new(),
    )
    .await
    .with_context(|| format!("drive admitted run of workflow {id}"))?;

    Ok(WorkflowRunReport {
        workflow_id: id,
        name,
        schema_version,
        run_id: driven.run_id,
        status: driven.status,
        error: driven.error,
    })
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
    use hylla_settings::SettingsDb;
    use hylla_workflow::{DEFINITION_SCHEMA_VERSION, Graph, Inputs, Node, WorkflowPersistError};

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
    /// app_data_dir, and declares the lagom policy root the run leg resolves.
    ///
    /// The policy root is a REQUIRED declaration (`resolve_policy_root` refuses an
    /// absent one rather than guessing), so it is pinned into the sandbox too — a
    /// value outside it would reach assets this test does not own.
    fn pinned_config(dir: &std::path::Path) -> camino::Utf8PathBuf {
        assert!(
            std::env::var_os("HYLLA_DATA_DIR").is_none(),
            "HYLLA_DATA_DIR must be unset for this test to be hermetic"
        );
        let path = camino::Utf8PathBuf::from_path_buf(dir.join("hylla.toml")).unwrap();
        std::fs::write(
            &path,
            format!(
                "data_dir = {:?}\n[lagom]\npolicy_root = {:?}\n",
                dir.join("state").to_str().unwrap(),
                dir.join("policies").to_str().unwrap(),
            ),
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
            graph: Graph {
                nodes: vec![Node::Agent {
                    id: "a".into(),
                    agent_type: "enrichment".into(),
                    inputs: Inputs::new(),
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
