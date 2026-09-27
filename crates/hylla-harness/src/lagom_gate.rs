//! The lagom gate runs inside a Hylla binary, so lagom is never a separate install.
//!
//! A spawn's `.mcp.json` launches [`GateProgram`] with [`gate_args`]. That binary sees
//! [`GATE_SUBCOMMAND`] first, hands its argv to [`gate_invocation`], and serves the persisted
//! record on its own stdio through [`serve_gate`] — lagom's proxy, linked. The record format and
//! the proxy reading it come from one build, so they cannot disagree.
//!
//! The program is resolved by the CALLER (its own executable) and passed in: this crate reads no
//! environment.

use std::ffi::OsString;

use camino::{Utf8Path, Utf8PathBuf};
use thiserror::Error;

use crate::gate::{GateError, UpstreamCommand, load_mint, refire};

/// First argument a Hylla binary answers by serving a gate instead of its usual work.
pub const GATE_SUBCOMMAND: &str = "lagom-gate";

/// The one gate action: replay a persisted record verbatim.
pub const GATE_ACTION: &str = "refire";

const RECORD_FLAG: &str = "--record";

/// Why a gate could not be named, parsed or served.
#[derive(Debug, Error)]
pub enum LagomGateError {
    /// The gate program is not an absolute path. A spawned harness launches it from its own cwd
    /// with its own `PATH`, so anything else could start a different binary.
    #[error("gate program `{path}` is not an absolute path")]
    RelativeProgram {
        /// The path as given.
        path: String,
    },
    /// The argv after [`GATE_SUBCOMMAND`] is not `refire --record <path> [-- <upstream>…]`.
    #[error(
        "`{GATE_SUBCOMMAND}` expects `{GATE_ACTION} {RECORD_FLAG} <mint.json> [-- <upstream>…]`: \
         {reason}"
    )]
    Argv {
        /// What was wrong.
        reason: String,
    },
    /// The persisted record could not be read.
    #[error(transparent)]
    Record(#[from] GateError),
    /// The trailing upstream is not the one the record carries. The record is what was
    /// verified at mint, so a different command is refused rather than run.
    #[error("gate upstream `{given}` is not the recorded upstream `{recorded}`")]
    UpstreamMismatch {
        /// The recorded command and args, space-joined.
        recorded: String,
        /// The trailing command and args, space-joined.
        given: String,
    },
    /// lagom refused or failed: spawn, the upstream probe, drift, or the bridge.
    #[error("lagom gate: {0}")]
    Proxy(#[from] lagom_proxy::ProxyError),
}

/// The absolute path of a Hylla binary that answers [`GATE_SUBCOMMAND`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateProgram(Utf8PathBuf);

impl GateProgram {
    /// # Errors
    /// [`LagomGateError::RelativeProgram`].
    pub fn new(path: impl Into<Utf8PathBuf>) -> Result<Self, LagomGateError> {
        let path = path.into();
        if path.is_absolute() {
            Ok(Self(path))
        } else {
            Err(LagomGateError::RelativeProgram {
                path: path.into_string(),
            })
        }
    }

    /// The program path.
    #[must_use]
    pub fn path(&self) -> &Utf8Path {
        &self.0
    }
}

/// The argv after the program that serves `record_path` in front of `upstream`.
///
/// The upstream rides along so the entry reads as what it launches; [`serve_gate`] refuses it
/// unless it equals the record's.
#[must_use]
pub fn gate_args(record_path: &Utf8Path, upstream: &UpstreamCommand) -> Vec<String> {
    let mut args = vec![
        GATE_SUBCOMMAND.to_owned(),
        GATE_ACTION.to_owned(),
        RECORD_FLAG.to_owned(),
        record_path.as_str().to_owned(),
        "--".to_owned(),
        upstream.command.clone(),
    ];
    args.extend(upstream.args.iter().cloned());
    args
}

/// A parsed gate argv.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateInvocation {
    /// The persisted mint record.
    pub record: Utf8PathBuf,
    /// The trailing upstream, command first; empty when none was given.
    pub upstream: Vec<String>,
}

/// `None` when `args` (program first) does not ask for the gate; otherwise the parsed
/// invocation or why it is malformed.
#[must_use]
pub fn gate_invocation(args: &[OsString]) -> Option<Result<GateInvocation, LagomGateError>> {
    if args.get(1).is_none_or(|a| a != GATE_SUBCOMMAND) {
        return None;
    }
    Some(parse_gate(&args[2..]))
}

fn argv_error(reason: impl Into<String>) -> LagomGateError {
    LagomGateError::Argv {
        reason: reason.into(),
    }
}

fn parse_gate(args: &[OsString]) -> Result<GateInvocation, LagomGateError> {
    let args: Vec<&str> = args
        .iter()
        .map(|a| {
            a.to_str()
                .ok_or_else(|| argv_error(format!("argument {a:?} is not UTF-8")))
        })
        .collect::<Result<_, _>>()?;
    let [action, flag, record, rest @ ..] = args.as_slice() else {
        return Err(argv_error("too few arguments"));
    };
    if *action != GATE_ACTION {
        return Err(argv_error(format!("unknown action `{action}`")));
    }
    if *flag != RECORD_FLAG {
        return Err(argv_error(format!(
            "expected `{RECORD_FLAG}`, found `{flag}`"
        )));
    }
    let upstream = match rest {
        [] => Vec::new(),
        ["--", upstream @ ..] if !upstream.is_empty() => {
            upstream.iter().map(|&s| s.to_owned()).collect()
        }
        ["--"] => return Err(argv_error("`--` names no upstream")),
        [other, ..] => return Err(argv_error(format!("unexpected argument `{other}`"))),
    };
    Ok(GateInvocation {
        record: Utf8PathBuf::from(*record),
        upstream,
    })
}

/// Serves `invocation`'s record on this process's stdio until the harness or upstream closes.
///
/// The record is replayed verbatim ([`refire`]); lagom then spawns the recorded upstream, checks
/// the policy against its live `tools/list`, and bridges. Nothing but JSON-RPC reaches stdout.
///
/// # Errors
/// [`LagomGateError::Record`], [`LagomGateError::UpstreamMismatch`], [`LagomGateError::Proxy`].
pub async fn serve_gate(invocation: GateInvocation) -> Result<(), LagomGateError> {
    let record = load_mint(&invocation.record).await?;
    let resolved = refire(&record);
    let recorded: Vec<&str> = std::iter::once(resolved.upstream.command.as_str())
        .chain(resolved.upstream.args.iter().map(String::as_str))
        .collect();
    if !invocation.upstream.is_empty() && invocation.upstream != recorded {
        return Err(LagomGateError::UpstreamMismatch {
            recorded: recorded.join(" "),
            given: invocation.upstream.join(" "),
        });
    }
    let server = lagom_proxy::spawn_and_validate(resolved).await?;
    server.run(None, record.run_id).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(tokens: &[&str]) -> Vec<OsString> {
        tokens.iter().map(OsString::from).collect()
    }

    #[test]
    fn only_the_gate_subcommand_is_claimed() {
        for tokens in [
            &["hylla"][..],
            &["hylla", "serve"],
            &["hylla", "refire", "--record", "/r"],
        ] {
            assert!(gate_invocation(&argv(tokens)).is_none(), "{tokens:?}");
        }
    }

    #[test]
    fn the_seeded_argv_round_trips() {
        let upstream = UpstreamCommand {
            command: "/bin/hylla".into(),
            args: vec!["serve".into(), "--artifact-id".into(), "a b".into()],
            env: Vec::new(),
        };
        let mut tokens = vec![OsString::from("/bin/hylla")];
        tokens.extend(
            gate_args(Utf8Path::new("/run/mint.json"), &upstream)
                .into_iter()
                .map(OsString::from),
        );
        let got = gate_invocation(&tokens).expect("claimed").expect("parses");
        assert_eq!(got.record, "/run/mint.json");
        assert_eq!(
            got.upstream,
            ["/bin/hylla", "serve", "--artifact-id", "a b"]
        );

        let bare = gate_invocation(&argv(&["h", GATE_SUBCOMMAND, "refire", "--record", "/m"]))
            .expect("claimed")
            .expect("parses");
        assert!(bare.upstream.is_empty());
    }

    #[test]
    fn a_malformed_gate_argv_is_refused_naming_the_fault() {
        for (tokens, needle) in [
            (&["h", GATE_SUBCOMMAND][..], "too few"),
            (
                &["h", GATE_SUBCOMMAND, "serve", "--record", "/m"],
                "unknown action",
            ),
            (
                &["h", GATE_SUBCOMMAND, "refire", "--config", "/m"],
                "--record",
            ),
            (
                &["h", GATE_SUBCOMMAND, "refire", "--record", "/m", "--"],
                "no upstream",
            ),
            (
                &["h", GATE_SUBCOMMAND, "refire", "--record", "/m", "x"],
                "unexpected",
            ),
        ] {
            let err = gate_invocation(&argv(tokens))
                .expect("claimed")
                .expect_err("refused");
            assert!(matches!(err, LagomGateError::Argv { .. }), "{err:?}");
            assert!(err.to_string().contains(needle), "{tokens:?}: {err}");
        }
    }

    #[test]
    fn a_relative_gate_program_is_refused() {
        assert!(matches!(
            GateProgram::new("hylla"),
            Err(LagomGateError::RelativeProgram { .. })
        ));
        assert_eq!(
            GateProgram::new("/bin/hylla").expect("absolute").path(),
            "/bin/hylla"
        );
    }

    /// A trailing upstream other than the recorded one never starts: refused before any spawn.
    #[tokio::test]
    async fn a_trailing_upstream_other_than_the_recorded_one_is_refused() {
        let dir = tempfile::tempdir().expect("tmp");
        let root = Utf8Path::from_path(dir.path()).expect("utf8");
        let run = crate::RunDir::new(root, "r").seed().await.expect("seed");
        let base = lagom_core::document::parse(
            r#"{"lagom_policy":1,"default_presence":"drop","tools":{}}"#,
        )
        .expect("policy");
        let recorded = UpstreamCommand {
            command: "/bin/hylla".into(),
            args: vec!["serve".into()],
            env: Vec::new(),
        };
        let record = crate::gate::mint_gate("r", &base, None, recorded).expect("mint");
        let path = crate::gate::persist_mint(
            &run,
            &record,
            &crate::gate::AuthorityAdmission::from_overlay(None),
        )
        .await
        .expect("persist");
        let err = serve_gate(GateInvocation {
            record: path,
            upstream: vec!["/bin/sh".into(), "-c".into(), "true".into()],
        })
        .await
        .expect_err("refused");
        match err {
            LagomGateError::UpstreamMismatch { recorded, given } => {
                assert_eq!(recorded, "/bin/hylla serve");
                assert_eq!(given, "/bin/sh -c true");
            }
            other => panic!("expected UpstreamMismatch, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_missing_record_is_refused_naming_it() {
        let err = serve_gate(GateInvocation {
            record: "/nonexistent/mint.json".into(),
            upstream: Vec::new(),
        })
        .await
        .expect_err("refused");
        assert!(
            matches!(err, LagomGateError::Record(GateError::Read { .. })),
            "{err:?}"
        );
        assert!(err.to_string().contains("/nonexistent/mint.json"), "{err}");
    }
}
