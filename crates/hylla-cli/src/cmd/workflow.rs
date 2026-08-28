//! `hylla workflow run <workflow-id>` — resolves the DECLARED workflow
//! definition named by `workflow-id` out of `settings.db` and validates the
//! authority tuple it would run under.
//!
//! HARDCODE NOTHING (HYLLA.md §1, supreme): `workflow_id` NAMES a
//! user-declared definition; nothing about a workflow's shape — no route, no
//! fusion, no judge, no hook, no taxonomy — appears in this module. A missing
//! declaration is a fail-loud error, NEVER a compiled-in default.
//!
//! Scope note: engine assembly lives in `hylla-runtime` (its `run` module),
//! which this crate does not yet depend on; wiring the execution leg is a
//! later droplet. This handler is the declaration-resolution half, and it
//! returns the resolved [`WorkflowDef`] rather than executing it.

use anyhow::Context;
use camino::Utf8Path;
use clap::Args;
use clap::builder::NonEmptyStringValueParser;
use hylla_model::ArtifactRef;
use hylla_settings::WorkflowDef;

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
    /// admission is T1-strict, so a run with no capability has no authority to
    /// be admitted under, and an empty string would be authority in name only.
    ///
    /// SECRET-CLASS (D2-α): it is never logged, never persisted, and never
    /// interpolated into an error message — only a hash of it may ever reach
    /// disk. A value that reaches disk is a breach, so this module reads the
    /// field nowhere.
    #[arg(long, value_parser = NonEmptyStringValueParser::new())]
    pub capability: String,
}

/// Resolves `args.workflow_id` to its declared [`WorkflowDef`] under the
/// `settings.db` that `hylla-config`'s cascade (via [`common::open_settings_db`],
/// the SOLE env/config reader — never `std::env` here) locates.
///
/// Validates the authority tuple FIRST: [`ArtifactRef::new`] rejects an empty
/// `artifact_id`/`branch` before any db is opened, so a malformed scope can
/// never reach storage.
///
/// # Errors
/// Empty/invalid `--artifact-id`/`--branch`, settings-db open/read failure, or
/// no definition declared under `workflow_id`.
pub async fn run(
    config_path: Option<&Utf8Path>,
    args: WorkflowArgs,
) -> anyhow::Result<WorkflowDef> {
    let artifact = ArtifactRef::new(args.artifact_id, args.branch)
        .context("construct ArtifactRef from --artifact-id/--branch")?;
    let db = common::open_settings_db(config_path).await?;
    let id = args.workflow_id;
    db.workflow_get(&id)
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

    use super::*;

    /// Test-only `Parser` wrapper: `WorkflowArgs` is an `Args` fragment and the
    /// `workflow` subcommand is not yet in `Commands` (a later droplet owns
    /// `cmd/mod.rs`), so `Cli::parse_from` cannot reach it. Flattening gives the
    /// SAME clap parse of the SAME production struct.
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

    /// T1-strict admission: omitting `--capability` is a typed clap refusal,
    /// never an unauthorized run.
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
}
