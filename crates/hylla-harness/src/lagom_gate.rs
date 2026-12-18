//! The lagom gate runs inside a Hylla binary, so lagom is never a separate install.
//!
//! A spawn's `.mcp.json` launches [`GateProgram`] with [`gate_args`]. That binary sees
//! [`GATE_SUBCOMMAND`] first, hands its argv to [`gate_invocation`], and serves the persisted
//! record on its own stdio through [`serve_gate`] — lagom's proxy, linked. The record format and
//! the proxy reading it come from one build, so they cannot disagree.
//!
//! The program is resolved by the CALLER (its own executable) and passed in: this crate reads no
//! environment.
//!
//! **The record's digest.** The start entry carries the SHA-256 of the record bytes the mint
//! wrote ([`RecordDigest`]). At each start the gate reads the record once, compares that
//! buffer's digest with the entry's, and parses and serves that same buffer
//! ([`load_mint_checked`]). An entry with no digest, a malformed one, or a record that does not
//! match is refused before any upstream starts.
//!
//! This check is an alarm at the gate's next start, not a wall. A match is evidence that the record
//! agrees with that start entry; it does not authenticate the run or establish that its policy was
//! authorized. It does not catch a joint edit of the record and the entry, an entry pointed at
//! another run's valid record and digest, an entry that skips the gate, a change to the settings
//! store, or a replaced Hylla program. A change made while a gate runs and put back before the next
//! start is not seen.

use std::ffi::OsString;
use std::num::NonZeroU64;
use std::time::Duration;

use camino::{Utf8Path, Utf8PathBuf};
use lagom_proxy::ProbeDeadline;
use thiserror::Error;

use crate::gate::{GateError, RecordDigest, UpstreamCommand, load_mint_checked, refire};

/// First argument a Hylla binary answers by serving a gate instead of its usual work.
pub const GATE_SUBCOMMAND: &str = "lagom-gate";

/// The one gate action: replay a persisted record verbatim.
pub const GATE_ACTION: &str = "refire";

const RECORD_FLAG: &str = "--record";

const DIGEST_FLAG: &str = "--sha256";

const SEPARATOR: &str = "--";

/// The flags after [`GATE_ACTION`], each followed by its value, in the one order
/// [`GateInvocation::to_args`] writes and [`parse_gate`] requires. Both read this list, so the
/// writer and the reader cannot drift apart.
const GATE_FLAGS: [&str; 2] = [RECORD_FLAG, DIGEST_FLAG];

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
    /// The argv after [`GATE_SUBCOMMAND`] is not
    /// `refire --record <path> --sha256 <digest> [-- <upstream>…]`.
    #[error(
        "`{GATE_SUBCOMMAND}` expects `{GATE_ACTION} {RECORD_FLAG} <mint.json> {DIGEST_FLAG} \
         <digest> [-- <upstream>…]`: {reason}"
    )]
    Argv {
        /// What was wrong.
        reason: String,
    },
    /// The start entry carries no digest for its record, so the gate cannot compare the record
    /// and refuses before any upstream starts. Starting the same entry again cannot supply the
    /// digest; a freshly minted connection carries one.
    ///
    /// This check is an alarm at the gate's next start, not a wall. A match is evidence that the
    /// record agrees with that start entry; it does not authenticate the run or establish that its
    /// policy was authorized. It does not catch a joint edit of the record and the entry, an entry
    /// pointed at another run's valid record and digest, an entry that skips the gate, a change to
    /// the settings store, or a replaced Hylla program. A change made while a gate runs and put
    /// back before the next start is not seen.
    #[error(
        "this start entry carries no `{DIGEST_FLAG}` for the record {record}, so the gate cannot \
         check it: mint a fresh connection, because starting this same entry again cannot supply \
         the missing digest"
    )]
    DigestMissing {
        /// The record path the entry names.
        record: String,
    },
    /// The start entry's digest is not one SHA-256 digest written as 64 lowercase hex
    /// characters, so the gate refuses before any upstream starts.
    ///
    /// This check is an alarm at the gate's next start, not a wall. A match is evidence that the
    /// record agrees with that start entry; it does not authenticate the run or establish that its
    /// policy was authorized. It does not catch a joint edit of the record and the entry, an entry
    /// pointed at another run's valid record and digest, an entry that skips the gate, a change to
    /// the settings store, or a replaced Hylla program. A change made while a gate runs and put
    /// back before the next start is not seen.
    #[error(
        "this start entry's `{DIGEST_FLAG}` is not one SHA-256 digest ({reason}): mint a fresh \
         connection"
    )]
    DigestMalformed {
        /// What was wrong.
        reason: String,
    },
    /// The persisted record could not be read or parsed, or does not match the start entry
    /// ([`GateError::RecordMismatch`]).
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

/// The argv after the program that serves `record_path` in front of `upstream`, carrying
/// `record_digest`, the digest of the bytes the mint wrote there.
///
/// The upstream rides along so the entry reads as what it launches; [`serve_gate`] refuses it
/// unless it equals the record's.
#[must_use]
pub fn gate_args(
    record_path: &Utf8Path,
    record_digest: RecordDigest,
    upstream: &UpstreamCommand,
) -> Vec<String> {
    GateInvocation {
        record: record_path.to_path_buf(),
        record_digest,
        upstream: std::iter::once(&upstream.command)
            .chain(&upstream.args)
            .cloned()
            .collect(),
    }
    .to_args()
}

/// A parsed gate argv.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateInvocation {
    /// The persisted mint record.
    pub record: Utf8PathBuf,
    /// The digest the start entry carries for [`Self::record`].
    pub record_digest: RecordDigest,
    /// The trailing upstream, command first; empty when none was given.
    pub upstream: Vec<String>,
}

impl GateInvocation {
    /// The argv after the program, [`GATE_SUBCOMMAND`] first, in the layout [`gate_invocation`]
    /// reads back.
    #[must_use]
    pub fn to_args(&self) -> Vec<String> {
        let values = [
            self.record.as_str().to_owned(),
            self.record_digest.to_string(),
        ];
        let mut args = vec![GATE_SUBCOMMAND.to_owned(), GATE_ACTION.to_owned()];
        for (flag, value) in GATE_FLAGS.into_iter().zip(values) {
            args.push(flag.to_owned());
            args.push(value);
        }
        if !self.upstream.is_empty() {
            args.push(SEPARATOR.to_owned());
            args.extend(self.upstream.iter().cloned());
        }
        args
    }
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
    let [action, rest @ ..] = args.as_slice() else {
        return Err(argv_error("too few arguments"));
    };
    let mut rest = rest;
    if *action != GATE_ACTION {
        return Err(argv_error(format!("unknown action `{action}`")));
    }
    let mut values = [""; GATE_FLAGS.len()];
    for (at, flag) in GATE_FLAGS.into_iter().enumerate() {
        rest = match rest {
            [given, found, tail @ ..] if *given == flag && *found != SEPARATOR => {
                values[at] = *found;
                tail
            }
            // An entry minted before records carried a digest ends its flags here.
            [] | [SEPARATOR, ..] if flag == DIGEST_FLAG => {
                return Err(LagomGateError::DigestMissing {
                    record: values[0].to_owned(),
                });
            }
            [] => return Err(argv_error("too few arguments")),
            [given, ..] if *given == flag => {
                return Err(argv_error(format!("`{flag}` names no value")));
            }
            [given, ..] => {
                return Err(argv_error(format!("expected `{flag}`, found `{given}`")));
            }
        };
    }
    let [record, digest] = values;
    let upstream = match rest {
        [] => Vec::new(),
        [SEPARATOR, upstream @ ..] if !upstream.is_empty() => {
            upstream.iter().map(|&s| s.to_owned()).collect()
        }
        [SEPARATOR] => return Err(argv_error("`--` names no upstream")),
        [DIGEST_FLAG, ..] => {
            return Err(LagomGateError::DigestMalformed {
                reason: format!("`{DIGEST_FLAG}` is given more than once"),
            });
        }
        [other, ..] => return Err(argv_error(format!("unexpected argument `{other}`"))),
    };
    let record_digest =
        digest
            .parse::<RecordDigest>()
            .map_err(|e| LagomGateError::DigestMalformed {
                // The supplied text is never shown: it is unvalidated and may hold anything.
                reason: e.to_string(),
            })?;
    Ok(GateInvocation {
        record: Utf8PathBuf::from(record),
        record_digest,
        upstream,
    })
}

/// Serves `invocation`'s record on this process's stdio until the harness or upstream closes.
///
/// The record is read once and checked against the entry's digest before it is parsed
/// ([`load_mint_checked`]), so a record that does not match never reaches lagom. The record is
/// then replayed verbatim ([`refire`]); lagom spawns the recorded upstream, checks the policy
/// against its live `tools/list`, and bridges. Nothing but JSON-RPC reaches stdout.
///
/// # Errors
/// [`LagomGateError::Record`] (with [`GateError::RecordMismatch`] when the record does not match
/// the entry), [`LagomGateError::UpstreamMismatch`], [`LagomGateError::Proxy`].
pub async fn serve_gate(invocation: GateInvocation) -> Result<(), LagomGateError> {
    serve_with_deadline(invocation, ProbeDeadline::default()).await
}

/// Applies the host's budget only to a verified board-channel upstream.
///
/// # Errors
/// As [`serve_gate`].
pub async fn serve_gate_with_board_deadline(
    invocation: GateInvocation,
    budget_ms: NonZeroU64,
) -> Result<(), LagomGateError> {
    let deadline = ProbeDeadline::new(Duration::from_millis(budget_ms.get()))
        .expect("nonzero milliseconds give a positive deadline");
    serve_with_deadline(invocation, deadline).await
}

async fn serve_with_deadline(
    invocation: GateInvocation,
    deadline: ProbeDeadline,
) -> Result<(), LagomGateError> {
    let record = load_mint_checked(&invocation.record, invocation.record_digest).await?;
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
    let board_channel = matches!(resolved.upstream.args.as_slice(), [serve, flag, _] if serve == "serve" && flag == "--board-channel");
    let server = if board_channel {
        lagom_proxy::spawn_and_validate_with_deadline(resolved, deadline).await?
    } else {
        lagom_proxy::spawn_and_validate(resolved).await?
    };
    server.run(None, record.run_id).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gate::{AuthorityAdmission, MintRecord, PersistedMint, mint_gate, persist_mint};

    /// Ends a start whose stand-in upstream never answers; the stand-in itself exits at once.
    const START_CEILING: Duration = Duration::from_secs(60);

    fn argv(tokens: &[&str]) -> Vec<OsString> {
        tokens.iter().map(OsString::from).collect()
    }

    /// A harmless upstream this test owns: `/bin/sh` writes `marker` when started, then exits.
    /// The marker is the observable start; a proxy error alone proves neither outcome.
    fn stand_in(marker: &Utf8Path) -> UpstreamCommand {
        UpstreamCommand {
            command: "/bin/sh".into(),
            args: vec!["-c".into(), format!("printf started > '{marker}'")],
            env: Vec::new(),
        }
    }

    /// A record over `upstream`, persisted in a run under `root` as a mint persists it. The run
    /// is handed back because its folder lasts only as long as it does.
    async fn persist_over(
        root: &Utf8Path,
        upstream: UpstreamCommand,
    ) -> (PersistedMint, MintRecord, crate::SeededRunDir) {
        let run = crate::RunDir::new(root, "r").seed().await.expect("seed");
        let base = lagom_core::document::parse(
            r#"{"lagom_policy":1,"default_presence":"drop","tools":{}}"#,
        )
        .expect("policy");
        let record = mint_gate("r", &base, None, upstream).expect("mint");
        let persisted = persist_mint(&run, &record, &AuthorityAdmission::from_overlay(None))
            .await
            .expect("persist");
        (persisted, record, run)
    }

    /// The gate start a host makes: claim the argv, and serve only what parses.
    async fn start(tokens: &[String]) -> Option<Result<(), LagomGateError>> {
        let mut argv = vec![OsString::from("/bin/hylla")];
        argv.extend(tokens.iter().map(OsString::from));
        let invocation = match gate_invocation(&argv).expect("claimed") {
            Ok(invocation) => invocation,
            Err(e) => return Some(Err(e)),
        };
        tokio::time::timeout(START_CEILING, serve_gate(invocation))
            .await
            .ok()
    }

    #[tokio::test(start_paused = true)]
    async fn board_gate_expires_at_the_host_deadline() {
        let dir = tempfile::tempdir().unwrap();
        let root = Utf8Path::from_path(dir.path()).unwrap();
        use std::os::unix::fs::PermissionsExt;
        let script = root.join("hylla");
        std::fs::write(&script, "#!/bin/sh\nexec sleep 300\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        let upstream = UpstreamCommand {
            command: script.to_string(),
            args: ["serve", "--board-channel", "fixture"]
                .map(String::from)
                .to_vec(),
            env: Vec::new(),
        };
        let (mint, _, _run) = persist_over(root, upstream).await;
        let invocation = GateInvocation {
            record: mint.path.clone(),
            record_digest: mint.digest,
            upstream: Vec::new(),
        };
        let err = serve_gate_with_board_deadline(invocation, NonZeroU64::new(17_000).unwrap())
            .await
            .unwrap_err();
        assert!(err.to_string().contains("17s"), "{err}");
    }

    #[cfg(unix)]
    #[tokio::test(start_paused = true)]
    async fn board_gate_accepts_a_probe_after_the_proxy_default() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let root = Utf8Path::from_path(dir.path()).unwrap();
        let script = root.join("upstream");
        let requested = root.join("requested");
        let release = root.join("release");
        std::fs::write(
            &script,
            format!(
                r#"#!/bin/sh
read -r init || exit 1
printf ready > '{requested}'
while ! test -f '{release}'; do sleep 0.01; done
printf '%s\n' '{{"jsonrpc":"2.0","id":"lagom-init-probe","result":{{}}}}'
read -r initialized && read -r list || exit 1
printf '%s\n' '{{"jsonrpc":"2.0","id":"lagom-drift-probe","result":{{"tools":[]}}}}'
"#
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        let upstream = UpstreamCommand {
            command: script.to_string(),
            args: ["serve", "--board-channel", "fixture"]
                .map(String::from)
                .to_vec(),
            env: Vec::new(),
        };
        let (mint, _, _run) = persist_over(root, upstream).await;
        let invocation = GateInvocation {
            record: mint.path,
            record_digest: mint.digest,
            upstream: Vec::new(),
        };
        let gate = tokio::spawn(serve_gate_with_board_deadline(
            invocation,
            NonZeroU64::new(17_000).unwrap(),
        ));
        // Keep the runtime runnable while the OS schedules the child: only our explicit
        // advance below may consume the probe's virtual budget.
        let wall = std::time::Instant::now();
        while !requested.exists() {
            assert!(
                !gate.is_finished() && wall.elapsed() < START_CEILING,
                "upstream never received initialize"
            );
            tokio::task::yield_now().await;
        }
        tokio::time::advance(Duration::from_secs(11)).await;
        std::fs::write(release, []).unwrap();
        while !gate.is_finished() {
            assert!(wall.elapsed() < START_CEILING, "gate did not finish");
            tokio::task::yield_now().await;
        }
        gate.await.unwrap().expect("both probes accepted");
    }

    fn started(marker: &Utf8Path) -> bool {
        marker.as_std_path().exists()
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

    /// What `gate_args` writes, `parse_gate` reads back whole, and writes again unchanged.
    ///
    /// Control: in `to_args`, zipping the values in the other order (the digest first) turns
    /// this red.
    #[test]
    fn the_seeded_argv_round_trips() {
        let upstream = UpstreamCommand {
            command: "/bin/hylla".into(),
            args: vec!["serve".into(), "--artifact-id".into(), "a b".into()],
            env: Vec::new(),
        };
        let digest = RecordDigest::of(b"record");
        let written = gate_args(Utf8Path::new("/run/mint.json"), digest, &upstream);
        let mut tokens = vec![OsString::from("/bin/hylla")];
        tokens.extend(written.iter().map(OsString::from));
        let got = gate_invocation(&tokens).expect("claimed").expect("parses");
        assert_eq!(
            got,
            GateInvocation {
                record: "/run/mint.json".into(),
                record_digest: digest,
                upstream: vec![
                    "/bin/hylla".into(),
                    "serve".into(),
                    "--artifact-id".into(),
                    "a b".into(),
                ],
            }
        );
        assert_eq!(got.to_args(), written);

        let hex = digest.to_string();
        let tokens = [
            "h",
            GATE_SUBCOMMAND,
            "refire",
            "--record",
            "/m",
            "--sha256",
            hex.as_str(),
        ];
        let bare = gate_invocation(&argv(&tokens))
            .expect("claimed")
            .expect("parses");
        assert!(bare.upstream.is_empty());
    }

    #[test]
    fn a_malformed_gate_argv_is_refused_naming_the_fault() {
        let hex = RecordDigest::of(b"record").to_string();
        let hex = hex.as_str();
        for (tokens, needle) in [
            (&["h", GATE_SUBCOMMAND][..], "too few"),
            (
                &["h", GATE_SUBCOMMAND, "serve", "--record", "/m"],
                "unknown action",
            ),
            (
                &["h", GATE_SUBCOMMAND, "refire", "--config", "/m"],
                "expected `--record`, found `--config`",
            ),
            (
                &["h", GATE_SUBCOMMAND, "refire", "--record"],
                "names no value",
            ),
            (
                &[
                    "h",
                    GATE_SUBCOMMAND,
                    "refire",
                    "--record",
                    "/m",
                    "--sha",
                    hex,
                ],
                "expected `--sha256`",
            ),
            (
                &[
                    "h",
                    GATE_SUBCOMMAND,
                    "refire",
                    "--record",
                    "/m",
                    "--sha256",
                    hex,
                    "--",
                ],
                "no upstream",
            ),
            (
                &[
                    "h",
                    GATE_SUBCOMMAND,
                    "refire",
                    "--record",
                    "/m",
                    "--sha256",
                    hex,
                    "x",
                ],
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

    /// The discriminating test. A record changed only by insignificant JSON whitespace still
    /// parses to the same record, and is refused as not matching its start entry: the stand-in
    /// never starts. The same record put back reaches the stand-in.
    ///
    /// Control: deleting the `found != want` refusal in `load_mint_checked` lets the changed
    /// record reach the stand-in, so its marker appears and this turns red.
    #[tokio::test]
    async fn a_whitespace_change_to_the_record_is_refused_and_the_unchanged_record_starts() {
        let dir = tempfile::tempdir().expect("tmp");
        let root = Utf8Path::from_path(dir.path()).expect("utf8");
        let marker = root.join("upstream-started");
        let upstream = stand_in(&marker);
        let (persisted, record, _run) = persist_over(root, upstream.clone()).await;
        let entry = gate_args(&persisted.path, persisted.digest, &upstream);
        let original = std::fs::read(persisted.path.as_std_path()).expect("read the record");
        let mut changed = original.clone();
        changed.push(b'\n');
        assert_eq!(
            serde_json::from_slice::<MintRecord>(&changed).expect("still parses"),
            record,
            "premise: the change is insignificant whitespace"
        );
        std::fs::write(persisted.path.as_std_path(), &changed).expect("change the record");

        match start(&entry).await {
            Some(Err(LagomGateError::Record(GateError::RecordMismatch { path, want, found }))) => {
                assert_eq!(path, persisted.path);
                assert_eq!(want, persisted.digest);
                assert_eq!(found, RecordDigest::of(&changed));
            }
            other => panic!("expected RecordMismatch, got {other:?}"),
        }
        assert!(!started(&marker), "the changed record reached the upstream");

        std::fs::write(persisted.path.as_std_path(), &original).expect("restore the record");
        let served = start(&entry).await;
        if let Some(Err(err)) = &served {
            assert!(
                matches!(err, LagomGateError::Proxy(_)),
                "the unchanged record was refused before lagom ran: {err}"
            );
        }
        assert!(
            started(&marker),
            "the unchanged record did not reach the upstream: {served:?}"
        );
    }

    /// The refusal's words are factual: the record, the two digests, and no claim of who or
    /// what changed it.
    ///
    /// Control: dropping `found` from the `RecordMismatch` message turns this red.
    #[test]
    fn the_mismatch_refusal_names_the_record_and_both_digests() {
        let want = RecordDigest::of(b"written");
        let found = RecordDigest::of(b"read");
        let text = LagomGateError::Record(GateError::RecordMismatch {
            path: "/run/lagom/mint.json".into(),
            want,
            found,
        })
        .to_string();
        assert!(
            text.starts_with("the record does not match this start entry"),
            "{text}"
        );
        let (want, found) = (want.to_string(), found.to_string());
        for part in ["/run/lagom/mint.json", want.as_str(), found.as_str()] {
            assert!(text.contains(part), "{part}: {text}");
        }
    }

    /// An entry with no digest and no upstream, the shape minted before records carried a digest
    /// (flags ending at the separator), and an entry whose only digest sits after the separator
    /// are each refused before the stand-in starts, though a valid record sits at the path. The
    /// words say to mint a fresh connection.
    ///
    /// Control: making the `[] | [SEPARATOR, ..]` arm of `parse_gate` `break` the flag loop
    /// instead of returning `DigestMissing` turns this red.
    #[tokio::test]
    async fn an_entry_without_a_digest_before_the_separator_is_refused_before_any_start() {
        let dir = tempfile::tempdir().expect("tmp");
        let root = Utf8Path::from_path(dir.path()).expect("utf8");
        let marker = root.join("upstream-started");
        let upstream = stand_in(&marker);
        let (persisted, _, _run) = persist_over(root, upstream.clone()).await;
        let head = |tail: &[&str]| -> Vec<String> {
            [
                GATE_SUBCOMMAND,
                GATE_ACTION,
                "--record",
                persisted.path.as_str(),
            ]
            .into_iter()
            .chain(tail.iter().copied())
            .map(str::to_owned)
            .collect()
        };
        let upstream_tokens: Vec<&str> = std::iter::once(upstream.command.as_str())
            .chain(upstream.args.iter().map(String::as_str))
            .collect();
        let hex = persisted.digest.to_string();
        let mut old = vec!["--"];
        old.extend(&upstream_tokens);
        let mut after = old.clone();
        after.extend(["--sha256", hex.as_str()]);
        for tail in [&[][..], old.as_slice(), after.as_slice()] {
            match start(&head(tail)).await {
                Some(Err(err @ LagomGateError::DigestMissing { .. })) => {
                    let text = err.to_string();
                    assert!(text.contains("mint a fresh connection"), "{text}");
                    assert!(text.contains(persisted.path.as_str()), "{text}");
                }
                other => panic!("{tail:?}: expected DigestMissing, got {other:?}"),
            }
        }
        assert!(
            !started(&marker),
            "an entry without a digest reached the upstream"
        );
    }

    /// A digest of the wrong length, one that is not lowercase hex, and two digests are each
    /// refused before the stand-in starts, though a valid record sits at the path and the
    /// doubled digest is the right one.
    ///
    /// Control: deleting the `[DIGEST_FLAG, ..]` arm of `parse_gate` turns the doubled case
    /// red: it then fails as a generic `Argv`, not `DigestMalformed`.
    #[tokio::test]
    async fn a_malformed_digest_is_refused_before_any_start() {
        let dir = tempfile::tempdir().expect("tmp");
        let root = Utf8Path::from_path(dir.path()).expect("utf8");
        let marker = root.join("upstream-started");
        let upstream = stand_in(&marker);
        let (persisted, _, _run) = persist_over(root, upstream.clone()).await;
        let hex = persisted.digest.to_string();
        let short = hex[..63].to_owned();
        let not_hex = format!("z{}", &hex[1..]);
        for (digests, needle) in [
            (vec![short.as_str()], "63 bytes"),
            (vec![not_hex.as_str()], "not lowercase hex"),
            (vec![hex.as_str(), hex.as_str()], "more than once"),
        ] {
            let mut tokens = vec![
                GATE_SUBCOMMAND.to_owned(),
                GATE_ACTION.to_owned(),
                "--record".to_owned(),
                persisted.path.to_string(),
            ];
            for digest in &digests {
                tokens.extend(["--sha256".to_owned(), (*digest).to_owned()]);
            }
            tokens.push("--".to_owned());
            tokens.push(upstream.command.clone());
            tokens.extend(upstream.args.iter().cloned());
            match start(&tokens).await {
                Some(Err(err @ LagomGateError::DigestMalformed { .. })) => {
                    assert!(err.to_string().contains(needle), "{digests:?}: {err}");
                }
                other => panic!("{digests:?}: expected DigestMalformed, got {other:?}"),
            }
        }
        assert!(!started(&marker), "a malformed digest reached the upstream");
    }

    /// The refusal of a malformed digest says what is wrong with its form and never repeats the
    /// supplied text, which is unvalidated and could hold anything.
    ///
    /// Control: putting the supplied digest back into `DigestMalformed`'s reason in `parse_gate`
    /// turns this red.
    #[test]
    fn a_malformed_digest_is_never_repeated_in_its_refusal() {
        let sentinel = "SENTINEL-not-a-digest\nsecond line";
        let argv: Vec<OsString> = [
            "/bin/hylla",
            GATE_SUBCOMMAND,
            GATE_ACTION,
            "--record",
            "/m",
            "--sha256",
            sentinel,
            "--",
            "/bin/true",
        ]
        .into_iter()
        .map(OsString::from)
        .collect();
        let err = gate_invocation(&argv)
            .expect("claimed")
            .expect_err("refused");
        assert!(
            matches!(err, LagomGateError::DigestMalformed { .. }),
            "{err:?}"
        );
        for shown in [err.to_string(), format!("{err:?}")] {
            assert!(!shown.contains("SENTINEL"), "{shown}");
            assert!(!shown.contains("second line"), "{shown}");
        }
    }

    /// A trailing upstream other than the recorded one never starts: refused before any spawn.
    #[tokio::test]
    async fn a_trailing_upstream_other_than_the_recorded_one_is_refused() {
        let dir = tempfile::tempdir().expect("tmp");
        let root = Utf8Path::from_path(dir.path()).expect("utf8");
        let recorded = UpstreamCommand {
            command: "/bin/hylla".into(),
            args: vec!["serve".into()],
            env: Vec::new(),
        };
        let (persisted, _, _run) = persist_over(root, recorded).await;
        let err = serve_gate(GateInvocation {
            record: persisted.path,
            record_digest: persisted.digest,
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
            record_digest: RecordDigest::of(b""),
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
