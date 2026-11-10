//! The runner behind a workflow `command` step (DL-725 item 1): one saved, declared argv run
//! through the same [`SpawnEngine`] agents run through, its whole stdout and stderr written to
//! files, and one `audit.db` row per run.
//!
//! Memory stays flat whatever the command prints: stdout streams to its file through a
//! [`CountingLineParser`], which keeps no line, and stderr streams to its own file beside a bounded
//! tail. The returned result carries sizes and hashes, never the bytes.
//!
//! The env VALUES a command receives exist only in the spawned process's environment. They are
//! never written to the audit row, which records what ran (the saved command's id, step and
//! policy) and how it ended, and never the argv or the environment.
//!
//! The audit handle is private and has no accessor.

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use camino::{Utf8Path, Utf8PathBuf};
use hylla_audit::{AuditDb, RunMeta};
use hylla_workflow::{CancelToken, CommandAttempt, CommandOutcome, CommandRunError, CommandStream};
use serde_json::json;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use xxhash_rust::xxh64::{Xxh64, xxh64};

use crate::outcome::OutcomeStatus;
use crate::spawn::{CountingLineParser, SpawnEngine, SpawnRequest};
use crate::workflow::outcome_label;

/// The `run_kind` of a command step's audit row.
pub const COMMAND_RUN_KIND: &str = "command";

/// `audit.db` requires a harness and a model on every row, and a command has neither. Making
/// both columns nullable needs a table rebuild, so a command row carries these declared labels
/// until that lands; card workflow-command-step-2026-11-05.
const COMMAND_HARNESS_LABEL: &str = "command";
/// See [`COMMAND_HARNESS_LABEL`].
const COMMAND_MODEL_LABEL: &str = "none";

/// Read size for hashing an output file: bounded, so hashing a large output costs no more memory
/// than a small one.
const HASH_CHUNK: usize = 64 * 1024;

/// One command, fully resolved for this run: env values were read from the environment by the
/// caller just now and live only here and in the spawned process.
#[derive(Clone)]
pub struct ResolvedCommand {
    /// The saved argv, verbatim.
    pub argv: Vec<String>,
    /// The COMPLETE environment of the process: the declared names and their values.
    pub env: BTreeMap<String, String>,
    /// Working directory.
    pub cwd: Utf8PathBuf,
    /// Deadline in milliseconds; the process group is killed when it lapses.
    pub timeout_ms: u64,
}

impl std::fmt::Debug for ResolvedCommand {
    /// Redacts every env value: a `Debug` line is an output surface.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResolvedCommand")
            .field("argv", &self.argv)
            .field("env", &crate::profile::RedactedEnv(&self.env))
            .field("cwd", &self.cwd)
            .field("timeout_ms", &self.timeout_ms)
            .finish()
    }
}

/// What a command run is recorded under in `audit.db`.
#[derive(Debug, Clone)]
pub struct CommandRunMeta {
    /// The workflow definition.
    pub workflow_id: String,
    /// The workflow run that ran the step.
    pub workflow_run_id: String,
    /// The step's instance key.
    pub step_key: String,
    /// The saved command's id.
    pub command_id: String,
    /// The command policy this run was checked against, as JSON.
    pub applied_policy_json: String,
    /// Which attempt of the step this run is, from 1.
    pub attempt: u32,
    /// How each earlier attempt of the step ended, oldest first. With this run's own, the row
    /// names every attempt so far, so a pass after a retry is on record.
    pub prior_attempts: Vec<CommandAttempt>,
}

/// A finished command run: its result and the `audit.db` row it was recorded as.
#[derive(Debug, Clone)]
pub struct CommandRun {
    /// The step's result.
    pub outcome: CommandOutcome,
    /// The audit row's run id.
    pub audit_run_id: String,
}

/// Runs resolved commands and records each one. Cheap to clone.
#[derive(Clone)]
pub struct CommandStepRunner {
    engine: SpawnEngine,
    audit: AuditDb,
    output_root: Utf8PathBuf,
}

impl CommandStepRunner {
    /// A runner spawning through `engine`, writing outputs under `output_root` and one row per
    /// run to `audit`.
    pub fn new(engine: SpawnEngine, audit: AuditDb, output_root: impl Into<Utf8PathBuf>) -> Self {
        Self {
            engine,
            audit,
            output_root: output_root.into(),
        }
    }

    /// Run `command` to its end, or until `cancel` fires.
    ///
    /// A non-zero exit, a timeout and a cancel are results, not errors: each returns a
    /// [`CommandRun`] with `passed: false` and is recorded.
    ///
    /// Output retention is not applied here; card workflow-command-step-2026-11-05 (PR 4).
    ///
    /// # Errors
    /// [`CommandRunError::Spawn`] when the output files cannot be made or the process cannot be
    /// started or drained; [`CommandRunError::Record`] when the output cannot be hashed or the
    /// audit row cannot be written.
    pub async fn run(
        &self,
        command: ResolvedCommand,
        meta: CommandRunMeta,
        cancel: CancelToken,
    ) -> Result<CommandRun, CommandRunError> {
        let run_id = Uuid::now_v7().to_string();
        // Hashed, so a run id holding a path character cannot steer where output lands.
        let folder = format!("{:016x}", xxh64(meta.workflow_run_id.as_bytes(), 0));
        let dir = self.output_root.join(&folder);
        tokio::fs::create_dir_all(dir.as_std_path())
            .await
            .map_err(|e| CommandRunError::Spawn(format!("create {dir}: {e}")))?;
        let stdout_id = format!("{folder}/{run_id}.stdout");
        let stderr_id = format!("{folder}/{run_id}.stderr");
        let stdout_path = self.output_root.join(&stdout_id);
        let stderr_path = self.output_root.join(&stderr_id);
        for path in [&stdout_path, &stderr_path] {
            tokio::fs::File::create(path.as_std_path())
                .await
                .map_err(|e| CommandRunError::Spawn(format!("create {path}: {e}")))?;
        }

        let program = command.argv.first().cloned().unwrap_or_default();
        let request = SpawnRequest {
            argv: command.argv,
            env: command.env,
            cwd: command.cwd,
            timeout_ms: command.timeout_ms,
            transcript: stdout_path.clone(),
            stderr_file: Some(stderr_path.clone()),
        };
        let (parser, counts) = CountingLineParser::with_counts();
        let harness_cancel = CancellationToken::new();
        let started_ms = now_ms();
        // Load-queue admission is not applied here; card workflow-command-step-2026-11-05 (PR 2).
        let mut run = std::pin::pin!(self.engine.run(
            request,
            Box::new(parser),
            harness_cancel.clone()
        ));
        let mut bridged = false;
        let outcome = loop {
            tokio::select! {
                biased;
                res = &mut run => break res,
                _ = cancel.cancelled(), if !bridged => {
                    harness_cancel.cancel();
                    bridged = true;
                }
            }
        }
        .map_err(|e| CommandRunError::Spawn(format!("run {program}: {e}")))?;
        let ended_ms = now_ms();

        let (stdout_bytes, stdout_hash) = hash_file(&stdout_path).await?;
        let (stderr_bytes, stderr_hash) = hash_file(&stderr_path).await?;
        if stdout_bytes != counts.bytes() {
            return Err(CommandRunError::Record(format!(
                "{stdout_path} holds {stdout_bytes} bytes, but the command wrote {}",
                counts.bytes()
            )));
        }

        let passed = outcome.status == OutcomeStatus::Success;
        let timed_out = outcome.status == OutcomeStatus::TimedOut;
        let mut attempt_log = meta.prior_attempts;
        attempt_log.push(CommandAttempt { passed, timed_out });
        let result = CommandOutcome {
            exit_code: outcome.exit_code,
            passed,
            timed_out,
            duration_ms: outcome.duration_ms,
            attempts: meta.attempt,
            attempt_log,
            stdout: CommandStream {
                id: stdout_id,
                bytes: stdout_bytes,
                xxh64: stdout_hash,
            },
            stderr: CommandStream {
                id: stderr_id,
                bytes: stderr_bytes,
                xxh64: stderr_hash,
            },
        };
        let usage = json!({
            "exit_code": result.exit_code,
            "timed_out": result.timed_out,
            "duration_ms": result.duration_ms,
            // This row is attempt `attempts`; `attempt_log` names it and every attempt before it.
            "attempts": result.attempts,
            "attempt_log": result.attempt_log,
            "stdout": {"bytes": result.stdout.bytes, "xxh64": result.stdout.xxh64},
            "stderr": {"bytes": result.stderr.bytes, "xxh64": result.stderr.xxh64},
        });
        let row = RunMeta {
            run_id: run_id.clone(),
            workflow_id: Some(meta.workflow_id),
            agent_id: meta.command_id,
            run_kind: COMMAND_RUN_KIND.to_owned(),
            step_key: Some(meta.step_key),
            harness: COMMAND_HARNESS_LABEL.to_owned(),
            model: COMMAND_MODEL_LABEL.to_owned(),
            started_ms,
            ended_ms: Some(ended_ms),
            outcome: outcome_label(outcome.status).to_owned(),
            usage_json: usage.to_string(),
            transcript_xxh64: result.stdout.xxh64.clone(),
            applied_deny_json: Some(meta.applied_policy_json),
            // The disposition only: the program's own stderr may echo a value it was handed,
            // and it is kept whole in the stderr file.
            failure_detail: (!result.passed).then(|| disposition(&outcome)),
            workflow_run_id: Some(meta.workflow_run_id),
            output_bytes: Some(i64::try_from(result.stdout.bytes).unwrap_or(i64::MAX)),
        };
        self.audit
            .promote(&row, &[], &[])
            .await
            .map_err(|e| CommandRunError::Record(format!("record command run {run_id}: {e}")))?;
        Ok(CommandRun {
            outcome: result,
            audit_run_id: run_id,
        })
    }
}

/// How a run that did not pass ended, without any of its output.
fn disposition(outcome: &crate::outcome::RunOutcome) -> String {
    match (outcome.status, outcome.exit_code) {
        (_, Some(code)) => format!("exit code {code}"),
        (OutcomeStatus::TimedOut, None) => format!("timed out after {} ms", outcome.duration_ms),
        (status, None) => outcome_label(status).to_owned(),
    }
}

/// Size and xxh64 (hex) of `path`, read in bounded chunks after an fsync.
async fn hash_file(path: &Utf8Path) -> Result<(u64, String), CommandRunError> {
    let owned = path.to_owned();
    tokio::task::spawn_blocking(move || {
        use std::io::Read;
        let fail = |e: std::io::Error| CommandRunError::Record(format!("read {owned}: {e}"));
        let mut file = std::fs::File::open(owned.as_std_path()).map_err(fail)?;
        file.sync_all().map_err(fail)?;
        let mut hasher = Xxh64::new(0);
        let mut buf = vec![0u8; HASH_CHUNK];
        let mut bytes = 0u64;
        loop {
            let n = file.read(&mut buf).map_err(fail)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            bytes += n as u64;
        }
        Ok((bytes, format!("{:016x}", hasher.digest())))
    })
    .await
    .map_err(|e| CommandRunError::Record(format!("hash {path}: {e}")))?
}

/// Wall clock as epoch milliseconds, for the caller-supplied audit timestamps.
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(i64::MAX)
}
