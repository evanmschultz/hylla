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
use camino::Utf8Path;
use clap::Args;
use clap::builder::NonEmptyStringValueParser;
use hylla_audit::AuditDb;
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
}

/// Mints a ROOT capability for `args.workflow_id`, durably records its LINEAGE in
/// the `audit.db` that `hylla-config`'s cascade locates (through
/// [`common::resolve_dirs`], the SOLE env reader — never `std::env` here), prints
/// the token on stdout and returns it.
///
/// Prints the BARE token, so the line feeds `hylla workflow run --capability`
/// verbatim; a decorated line would have to be edited, and an operator editing a
/// secret by hand is how it reaches a shell history.
///
/// ONE admission row per workflow id: a second mint is a loud
/// `AuditError::RunAlreadyExists`, never a silent second credential for one run.
///
/// # Errors
/// Data-dir resolution, audit-db open, a system clock before the Unix epoch, or an
/// already-admitted workflow id. No context on any arm carries the token.
pub async fn run(config_path: Option<&Utf8Path>, args: MintArgs) -> anyhow::Result<String> {
    let path = common::resolve_dirs(config_path)?.audit_db().path;
    if let Some(parent) = path.parent()
        && !parent.as_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("create parent directory for audit db {path}"))?;
    }
    let audit = AuditDb::open(&path)
        .await
        .with_context(|| format!("open audit db at {path}"))?;
    let created_ms = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .context("system clock is before the Unix epoch")?
            .as_millis(),
    )
    .context("epoch-millis timestamp overflows i64")?;
    let minted = mint_and_record_root(&audit, &args.workflow_id, &args.workflow_id, created_ms)
        .await
        .with_context(|| format!("record root admission for workflow {}", args.workflow_id))?;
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

    /// Test-only `Parser` wrapper: [`MintArgs`] is an `Args` fragment and the
    /// `capability` subcommand is not yet in `Commands` (a later droplet owns that
    /// dispatch arm), so `Cli::parse_from` cannot reach it. Flattening gives the
    /// SAME clap parse of the SAME production struct.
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

    /// Pins `data_dir` into the sandbox so the audit db never lands in the platform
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

    #[test]
    fn capability_mint_requires_a_workflow_id() {
        let err = Harness::try_parse_from(["hylla-capability-mint"])
            .expect_err("an absent workflow id must be rejected");
        assert_eq!(err.kind(), clap::error::ErrorKind::MissingRequiredArgument);
    }

    #[test]
    fn capability_mint_rejects_an_empty_workflow_id() {
        let err = Harness::try_parse_from(["hylla-capability-mint", ""])
            .expect_err("an empty workflow id must be rejected");
        assert_eq!(err.kind(), clap::error::ErrorKind::InvalidValue);
    }

    /// The token is readable back by its HASH out of the real on-disk audit db, and
    /// feeds the REAL `workflow run` command tree unedited.
    #[tokio::test]
    async fn capability_mint_token_is_admitted_and_feeds_workflow_run_verbatim() {
        let dir = tempfile::tempdir().unwrap();
        let config = pinned_config(dir.path());
        let token = run(
            Some(&config),
            MintArgs {
                workflow_id: "wf1".to_owned(),
            },
        )
        .await
        .expect("mint");

        let audit = AuditDb::open(dir.path().join("state").join("audit.db").to_str().unwrap())
            .await
            .expect("reopen the audit db the mint wrote");
        match audit
            .admission_by_capability_hash(&capability_hash(token.as_bytes()))
            .await
            .expect("lineage lookup")
        {
            AdmissionLineage::Unique(record) => {
                assert_eq!(record.workflow_run_id, "wf1");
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
            "wf1",
            "--artifact-id",
            "a",
            "--branch",
            "main",
            "--snapshot",
            "1",
            "--capability",
            &token,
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
        };
        let first = run(Some(&config), args()).await.expect("first mint");
        let err = run(Some(&config), args())
            .await
            .expect_err("re-minting an admitted workflow id fails loud");

        for rendered in [
            format!("{err}"),
            format!("{err:#}"),
            format!("{err:?}"),
            format!("{err:#?}"),
        ] {
            // Non-vacuity: the chain really did render, so the two absence
            // assertions below are scanning text and not an empty string.
            assert!(rendered.contains("wf-dup"), "real cause: {rendered}");
            assert!(!rendered.contains(&first), "a token leaked: {rendered}");
            assert!(
                !holds_a_uuid(&rendered),
                "a uuid-shaped value leaked: {rendered}"
            );
        }
    }
}
