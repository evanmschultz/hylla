//! `hylla workflow run <workflow-id>` — ADMITS the presented capability against
//! the requested scope, then resolves the DECLARED workflow definition named by
//! `workflow-id` out of `settings.db`.
//!
//! HARDCODE NOTHING (HYLLA.md §1, supreme): `workflow_id` NAMES a
//! user-declared definition; nothing about a workflow's shape — no route, no
//! fusion, no judge, no hook, no taxonomy — appears in this module. A missing
//! declaration is a fail-loud error, NEVER a compiled-in default.
//!
//! Admission is separate from execution: this handler returns the resolved
//! [`WorkflowDefinition`] and spawns nothing. Engine assembly lives in
//! `hylla-runtime`, so an unadmitted, undeclared or malformed workflow fails
//! before a run dir exists or any authority is spent.
//!
//! ADMISSION FIRST, before the settings read: a request nobody granted must not
//! be able to prove a definition exists by which error it gets back.

use anyhow::Context;
use camino::Utf8Path;
use clap::Args;
use clap::builder::NonEmptyStringValueParser;
use hylla_audit::AuditDb;
use hylla_model::ArtifactRef;
use hylla_runtime::admission::admit;
use hylla_workflow::WorkflowDefinition;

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
}

/// Admits the presented capability, then resolves `args.workflow_id` to its
/// declared [`WorkflowDefinition`] under the `settings.db` that `hylla-config`'s
/// cascade (via [`common::open_settings_db`], the SOLE env/config reader —
/// never `std::env` here) locates.
///
/// Resolution goes through [`WorkflowDefinition::load`], never the raw
/// `workflow_defs` row: the row's indexed `id`/`schema_version` columns are
/// UNVERIFIED against the serialized body, so a naive read would hand the caller
/// a declaration whose envelope and content disagree. The typed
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
/// fails the envelope/schema-version/validation gates, or no definition declared
/// under `workflow_id`.
pub async fn run(
    config_path: Option<&Utf8Path>,
    args: WorkflowArgs,
) -> anyhow::Result<WorkflowDefinition> {
    let artifact = ArtifactRef::new(args.artifact_id, args.branch)
        .context("construct ArtifactRef from --artifact-id/--branch")?;
    let id = args.workflow_id;
    let audit_path = common::resolve_dirs(config_path)?.audit_db().path;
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
    WorkflowDefinition::load(&db, &id)
        .await
        .with_context(|| format!("read declared workflow {id} from settings.db"))?
        .with_context(|| {
            format!(
                "no workflow declared under id {id} in settings.db (scope {}/{} @{})",
                artifact.artifact_id, artifact.branch, args.snapshot
            )
        })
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
        ]);
        assert_eq!(parsed.args.workflow_id, "wf1");
        assert_eq!(parsed.args.artifact_id, "a");
        assert_eq!(parsed.args.branch, "main");
        assert_eq!(parsed.args.snapshot, 1);
        assert_eq!(parsed.args.capability, "cap-token");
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

        let def = run(Some(&config), args(&minted.token))
            .await
            .expect("the minted capability admits and the declaration resolves");
        assert_eq!(def.id, WF_ID);
        assert_eq!(def.name, "Declared");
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

        let def = run(Some(&config), args(&minted.token))
            .await
            .expect("CONTROL: the well-formed declaration resolves");
        assert_eq!(def.id, WF_ID);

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
