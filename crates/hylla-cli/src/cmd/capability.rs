//! `hylla capability mint <workflow-id>` — the ONE surface that mints the token
//! `hylla workflow run --capability` already demands.
//!
//! CLI-ONLY BY RULING (DL-186): unforgeability rests on the tool allowlist, so a
//! mint reachable from MCP or a workflow node would dissolve the model.
//!
//! SECRET DISCIPLINE: the token is PRINTED and returned; only its hash crosses into
//! `audit.db`. It may never enter a `Report` (JSON-serialized), a `tracing` call, or
//! an error context — `main.rs` renders the whole `anyhow` chain to stderr, so one
//! interpolating `context()` is the leak.

use anyhow::Context;
use clap::Args;
use clap::builder::NonEmptyStringValueParser;
use hylla_runtime::admission::mint_and_record_root;

use crate::cmd::common;

/// CLI arguments for `hylla capability mint`.
#[derive(Debug, Args)]
pub struct MintArgs {
    /// Id of the workflow this capability admits — the SAME id `hylla workflow
    /// run` takes. MANDATORY and non-empty: it keys the admission row, and an
    /// empty key is a credential nothing can be attributed to.
    #[arg(value_parser = NonEmptyStringValueParser::new())]
    pub workflow_id: String,
    /// Corpus artifact the capability is granted over. Hylla infers NO default
    /// (HYLLA §1): a guessed scope grants authority nobody declared.
    #[arg(long, value_parser = NonEmptyStringValueParser::new())]
    pub artifact_id: String,
    /// Branch within the artifact — mandatory non-empty, like `ArtifactRef`.
    #[arg(long, value_parser = NonEmptyStringValueParser::new())]
    pub branch: String,
    /// Snapshot the grant is pinned to.
    #[arg(long)]
    pub snapshot: i64,
    /// Id of the run this capability admits. Absent, the run takes the workflow id, so a
    /// workflow runs once per data dir; name a new id to run it again. One capability per run id.
    #[arg(long, value_parser = NonEmptyStringValueParser::new())]
    pub run_id: Option<String>,
}

/// Mints a ROOT capability for `args.workflow_id`, durably records its LINEAGE in
/// the `audit.db` that `hylla-config`'s cascade locates (through
/// [`common::resolve_dirs`], the SOLE env reader — never `std::env` here), prints
/// the token on stdout and returns it.
///
/// Prints the BARE token so the line feeds `hylla workflow run --capability`
/// verbatim, with no editing step. Ergonomics only — the format buys NO
/// containment: the very next command carries the token in argv.
///
/// ONE admission row per run id: a second mint for the same run is refused, naming `--run-id`,
/// never a silent second credential for one run. The run id defaults to the workflow id.
///
/// The scope comes from the operator and nowhere else — no `main` fallback, no git-HEAD
/// inference — so the grant can never be wider than what was typed.
///
/// # Errors
/// Data-dir resolution, audit-db open, a system clock before the Unix epoch, or an
/// already-admitted workflow id. No context on any arm carries the token.
pub async fn run(env: &common::HostEnv, args: MintArgs) -> anyhow::Result<String> {
    let cascade = common::build_cascade_with_settings(env).await?;
    let path = hylla_config::resolve_data_dirs(&cascade, None)
        .context("resolve hylla data directories")?
        .audit_db()
        .path;
    if let Some(parent) = path.parent()
        && !parent.as_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("create parent directory for audit db {path}"))?;
    }
    let audit = common::open_audit_at(&cascade, &path).await?;
    let created_ms = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .context("system clock is before the Unix epoch")?
            .as_millis(),
    )
    .context("epoch-millis timestamp overflows i64")?;
    let run_id = args.run_id.as_deref().unwrap_or(&args.workflow_id);
    let minted = match mint_and_record_root(
        &audit,
        run_id,
        &args.workflow_id,
        &args.artifact_id,
        &args.branch,
        args.snapshot,
        created_ms,
    )
    .await
    {
        Ok(minted) => minted,
        Err(hylla_audit::AuditError::RunAlreadyExists { .. }) => anyhow::bail!(
            "run {run_id} of workflow {} already holds a capability; \
             to run it again, mint with --run-id <new id>",
            args.workflow_id
        ),
        Err(err) => {
            return Err(err).with_context(|| {
                format!("record root admission for workflow {}", args.workflow_id)
            });
        }
    };
    println!("{}", minted.token);
    Ok(minted.token)
}

#[cfg(test)]
mod tests {
    use clap::Parser;
    use hylla_audit::AdmissionLineage;
    use hylla_runtime::admission::capability_hash;

    use super::*;
    use crate::cmd::{Cli, Commands, WorkflowAction};

    /// Flattens the `Args` fragment so a refusal here is attributable to the arg
    /// contract alone, independent of dispatch wiring; the same cases through the
    /// wired `Cli` tree are locked in `cmd::mod`.
    #[derive(Debug, Parser)]
    struct Harness {
        #[command(flatten)]
        args: MintArgs,
    }

    /// Any 8-4-4-4-12 hex-and-dash run. The minted token is a uuid, so a `context()`
    /// that interpolated one is caught even when the test cannot know its value.
    fn holds_a_uuid(text: &str) -> bool {
        let chars: Vec<char> = text.chars().collect();
        chars.windows(36).any(|w| {
            w.iter().enumerate().all(|(i, c)| match i {
                8 | 13 | 18 | 23 => *c == '-',
                _ => c.is_ascii_hexdigit(),
            })
        })
    }

    /// The MINT's own contribution to a rendering. Sandbox paths are machine-supplied
    /// text and reach the chain through the path-interpolating arms, so a uuid inside
    /// one is not a leak and scanning it makes the oracle depend on the tempdir name.
    fn mint_contribution(rendered: &str, sandbox: &std::path::Path) -> String {
        rendered.replace(sandbox.to_str().unwrap(), "<sandbox>")
    }

    /// Pins the data root into the sandbox so the audit db never lands in the
    /// platform app_data_dir.
    fn pinned_config(dir: &std::path::Path) -> common::HostEnv {
        assert!(
            std::env::var_os("HYLLA_DATA_DIR").is_none(),
            "HYLLA_DATA_DIR must be unset for this test to be hermetic"
        );
        common::HostEnv::with_data_dir(
            &camino::Utf8PathBuf::from_path_buf(dir.join("state")).unwrap(),
        )
    }

    /// The scope flags every case below shares, so a refusal is attributable to the
    /// workflow id alone.
    const SCOPE: [&str; 6] = [
        "--artifact-id",
        "art",
        "--branch",
        "main",
        "--snapshot",
        "1",
    ];

    /// A full mint argv from [`SCOPE`] with ONE edit: `None` drops the flag and its
    /// value, `Some` substitutes the value.
    fn mint_argv(edited: &str, value: Option<&'static str>) -> Vec<&'static str> {
        let mut argv = vec!["hylla-capability-mint", "wf1"];
        for pair in SCOPE.chunks(2) {
            let (flag, original) = (pair[0], pair[1]);
            if flag != edited {
                argv.extend([flag, original]);
            } else if let Some(substitute) = value {
                argv.extend([flag, substitute]);
            }
        }
        argv
    }

    /// THE NO-DEFAULT LOCK, and the reason this droplet exists. Every scope flag
    /// omitted in turn is a MISSING argument, so no `default_value`, no git-HEAD
    /// read and no compiled constant can ever hand the mint a scope the operator
    /// did not type.
    #[test]
    fn capability_mint_refuses_to_supply_a_scope_the_operator_did_not_name() {
        for omitted in ["--artifact-id", "--branch", "--snapshot"] {
            let err = Harness::try_parse_from(mint_argv(omitted, None))
                .err()
                .unwrap_or_else(|| panic!("{omitted} was defaulted rather than demanded"));
            assert_eq!(
                err.kind(),
                clap::error::ErrorKind::MissingRequiredArgument,
                "{omitted}"
            );
        }
    }

    /// Present-but-empty is a DISTINCT outcome from absent: an empty artifact or
    /// branch names no scope at all, and `ArtifactRef` refuses it downstream.
    #[test]
    fn capability_mint_rejects_an_empty_scope_value() {
        for emptied in ["--artifact-id", "--branch"] {
            let err = Harness::try_parse_from(mint_argv(emptied, Some("")))
                .err()
                .unwrap_or_else(|| panic!("an empty {emptied} must be rejected"));
            assert_eq!(
                err.kind(),
                clap::error::ErrorKind::InvalidValue,
                "{emptied}"
            );
        }
    }

    /// The snapshot is `i64`, so an unparsable pin fails at the ARGUMENT layer —
    /// never coerced to zero, which would silently pin the grant to the empty graph.
    #[test]
    fn capability_mint_rejects_a_non_numeric_snapshot() {
        let err = Harness::try_parse_from(mint_argv("--snapshot", Some("HEAD")))
            .expect_err("a non-numeric snapshot must be rejected");
        assert_eq!(err.kind(), clap::error::ErrorKind::ValueValidation);
    }

    #[test]
    fn capability_mint_requires_a_workflow_id() {
        let err = Harness::try_parse_from(["hylla-capability-mint"].into_iter().chain(SCOPE))
            .expect_err("an absent workflow id must be rejected");
        assert_eq!(err.kind(), clap::error::ErrorKind::MissingRequiredArgument);
    }

    #[test]
    fn capability_mint_rejects_an_empty_workflow_id() {
        let err = Harness::try_parse_from(["hylla-capability-mint", ""].into_iter().chain(SCOPE))
            .expect_err("an empty workflow id must be rejected");
        assert_eq!(err.kind(), clap::error::ErrorKind::InvalidValue);
    }

    /// The token is readable back by its HASH out of the real on-disk audit db, and
    /// feeds the REAL `workflow run` command tree unedited.
    ///
    /// Every scope value here is deliberately implausible as a compiled default —
    /// no `main`, no `1`, no bare artifact name. A fixture that reuses a value a
    /// fallback might invent cannot distinguish a STORED scope from a hardcoded
    /// one, and hardcoding the scope is the exact defect this locks out.
    #[tokio::test]
    async fn capability_mint_token_is_admitted_and_feeds_workflow_run_verbatim() {
        let dir = tempfile::tempdir().unwrap();
        let config = pinned_config(dir.path());
        let token = run(
            &config,
            MintArgs {
                workflow_id: "wf-scope-lock-7ae1".to_owned(),
                artifact_id: "github.com/hylla/never-a-default-artifact".to_owned(),
                branch: "operator/typed-this-branch-9c1f".to_owned(),
                snapshot: 618_033_988,
                run_id: None,
            },
        )
        .await
        .expect("mint");

        let audit = hylla_audit::AuditDb::open(
            dir.path().join("state").join("audit.db").to_str().unwrap(),
            hylla_test_support::shipped_lock_policy(),
        )
        .await
        .expect("reopen the audit db the mint wrote");
        match audit
            .admission_by_capability_hash(&capability_hash(token.as_bytes()))
            .await
            .expect("lineage lookup")
        {
            AdmissionLineage::Unique(record) => {
                assert_eq!(record.workflow_run_id, "wf-scope-lock-7ae1");
                // Stored scope IS the typed scope: a grant recorded against another
                // artifact, branch or snapshot is authority nobody granted.
                assert_eq!(
                    record.artifact_id,
                    "github.com/hylla/never-a-default-artifact"
                );
                assert_eq!(record.branch, "operator/typed-this-branch-9c1f");
                assert_eq!(record.snapshot, 618_033_988);
                assert!(
                    !record.capability_hash.contains(&token),
                    "the stored digest is not the token"
                );
            }
            other => panic!("expected a unique admission, got {other:?}"),
        }

        match Cli::parse_from([
            "hylla",
            "workflow",
            "run",
            "wf-scope-lock-7ae1",
            "--artifact-id",
            "github.com/hylla/never-a-default-artifact",
            "--branch",
            "operator/typed-this-branch-9c1f",
            "--snapshot",
            "618033988",
            "--capability",
            &token,
            // The replay seed is a required operator argument with no default, so
            // a pasteable `workflow run` line must carry one. Its VALUE is
            // irrelevant to what this test grades — that the PRINTED TOKEN binds
            // verbatim — and it is deliberately unlike every scope value above, so
            // it cannot be read as something the mint supplied.
            "--hook-seed",
            "42",
        ])
        .command
        {
            Commands::Workflow {
                action: WorkflowAction::Run(args),
            } => assert_eq!(args.capability, token),
            other => panic!("the printed token must feed workflow run, got {other:?}"),
        }
    }

    /// The real leak vector: `main.rs` renders the FULL anyhow chain to stderr. A
    /// re-mint is the one deterministic failure with a live token in scope, so every
    /// rendering of it must carry neither the known first token nor any uuid at all.
    #[tokio::test]
    async fn capability_mint_error_chain_renders_no_token() {
        let dir = tempfile::tempdir().unwrap();
        let config = pinned_config(dir.path());
        let args = || MintArgs {
            workflow_id: "wf-dup".to_owned(),
            artifact_id: "art".to_owned(),
            branch: "main".to_owned(),
            snapshot: 1,
            run_id: None,
        };
        let first = run(&config, args()).await.expect("first mint");
        let err = run(&config, args())
            .await
            .expect_err("re-minting an admitted workflow id fails loud");

        for rendered in [
            format!("{err}"),
            format!("{err:#}"),
            format!("{err:?}"),
            format!("{err:#?}"),
        ] {
            let scoped = mint_contribution(&rendered, dir.path());
            // Non-vacuity: both renderings really did render, so the absence
            // assertions below are scanning text and not an empty string.
            assert!(rendered.contains("wf-dup"), "real cause: {rendered}");
            assert!(scoped.contains("wf-dup"), "real cause: {scoped}");
            assert!(!rendered.contains(&first), "a token leaked: {rendered}");
            assert!(
                !holds_a_uuid(&scoped),
                "a uuid-shaped value leaked: {scoped}"
            );
        }
    }

    /// A workflow runs again under a new `--run-id`, at a new scope; each run id still holds one
    /// capability, and the refusal of a reused one names the way out.
    #[tokio::test]
    async fn a_new_run_id_mints_a_second_run_and_each_run_id_holds_one_capability() {
        let dir = tempfile::tempdir().unwrap();
        let config = pinned_config(dir.path());
        let args = |run_id: Option<&str>, snapshot| MintArgs {
            workflow_id: "wf-rerun".to_owned(),
            artifact_id: "art".to_owned(),
            branch: "main".to_owned(),
            snapshot,
            run_id: run_id.map(str::to_owned),
        };
        run(&config, args(None, 1)).await.expect("first run");
        let refused = run(&config, args(None, 1_000_000))
            .await
            .expect_err("the default run id holds its capability");
        assert!(
            format!("{refused:#}").contains("--run-id"),
            "the refusal names the way out: {refused:#}"
        );

        let second = run(&config, args(Some("wf-rerun-2"), 1_000_000))
            .await
            .expect("a second run under its own id");
        let audit = hylla_audit::AuditDb::open(
            dir.path().join("state").join("audit.db").to_str().unwrap(),
            hylla_test_support::shipped_lock_policy(),
        )
        .await
        .expect("reopen");
        match audit
            .admission_by_capability_hash(&capability_hash(second.as_bytes()))
            .await
            .expect("lineage lookup")
        {
            AdmissionLineage::Unique(record) => {
                assert_eq!(record.workflow_run_id, "wf-rerun-2");
                assert_eq!(record.definition_ancestry, r#"["wf-rerun"]"#);
                assert_eq!(record.snapshot, 1_000_000);
            }
            other => panic!("expected a unique admission, got {other:?}"),
        }
        run(&config, args(Some("wf-rerun-2"), 1_000_000))
            .await
            .expect_err("a named run id also holds one capability");
    }

    /// Locks the scoping the leak oracle depends on: the uuid scan must measure the
    /// MINT, never the machine. The path-interpolating arm renders a data dir whose
    /// own name is a uuid, which an unscoped scan would report as a leak.
    #[tokio::test]
    async fn capability_mint_uuid_scan_measures_the_mint_not_the_sandbox_path() {
        let tmp = tempfile::tempdir().unwrap();
        let sandbox = tmp.path().join("11111111-2222-4333-8444-555555555555");
        // An audit db that is a DIRECTORY: the parent create succeeds and the open
        // fails, which is the arm that interpolates the resolved path.
        std::fs::create_dir_all(sandbox.join("state").join("audit.db")).unwrap();
        let config = pinned_config(&sandbox);
        let err = run(
            &config,
            MintArgs {
                workflow_id: "wf-open".to_owned(),
                artifact_id: "art".to_owned(),
                branch: "main".to_owned(),
                snapshot: 1,
                run_id: None,
            },
        )
        .await
        .expect_err("opening an audit db over a directory fails loud");

        for rendered in [
            format!("{err}"),
            format!("{err:#}"),
            format!("{err:?}"),
            format!("{err:#?}"),
        ] {
            assert!(rendered.contains("audit db"), "real cause: {rendered}");
            assert!(
                holds_a_uuid(&rendered),
                "the sandbox uuid must reach the chain or this locks nothing: {rendered}"
            );
            let scoped = mint_contribution(&rendered, &sandbox);
            assert!(
                !holds_a_uuid(&scoped),
                "a uuid-shaped value leaked: {scoped}"
            );
        }
    }
}
