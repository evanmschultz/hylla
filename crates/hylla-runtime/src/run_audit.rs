//! The end-of-run audit: once a workflow run reaches a terminal disposition, the streams of every
//! agent it spawned are read back from `audit.db`, the deterministic audit layer
//! ([`hylla_workflow::audit_workflow`]) runs over them, and the report is recorded against the
//! run.
//!
//! The agents come from `audit.db` rather than from the run's event log because a declared
//! fan-out spawns many agents inside ONE step, and only `audit.db` records each of them against
//! the run that spawned it.
//!
//! A drive that returns an ERROR may still have ended the run: once the engine has logged
//! `run_started`, an error is a run failure it logs as terminal, and the agents it spawned are
//! spent. Whether a failing drive got that far is the drive's OWN account ([`RunStart`](hylla_workflow::RunStart)), never a
//! read of the shared log: a drive refused before it started — a stale seed, a gate another drive
//! answered first — must not audit a run that drive left waiting, and event ids minted by
//! processes with different clocks do not sort in the order the drives ran.

use hylla_audit::{AuditDb, AuditError, RunMeta, WorkflowAudit};
use hylla_workflow::{
    AgentRunView, AuditReport, AuditReportError, RunReport, RunStart, RunStatus, ToolCallView,
    audit_workflow,
};

/// Why a finished run could not be audited. Every refusal names the agent run it refused.
#[derive(Debug, thiserror::Error)]
pub enum RunAuditError {
    /// Reading the run's agents or recording its report failed.
    #[error(transparent)]
    Audit(#[from] AuditError),
    /// An agent run the workflow run spawned recorded no answer size, so its share cannot be
    /// stated. Every promotion records one, so this row was written some other way.
    #[error(
        "agent run {agent_run_id:?} of workflow run {workflow_run_id:?} records no output_bytes"
    )]
    NoOutputBytes {
        /// The workflow run being audited.
        workflow_run_id: String,
        /// The agent run with no count.
        agent_run_id: String,
    },
    /// An agent run records a negative answer size. `audit.db` refuses one at the write, so this
    /// row was written some other way.
    #[error("agent run {agent_run_id:?} records a negative output_bytes {output_bytes}")]
    NegativeOutputBytes {
        /// The agent run with the count.
        agent_run_id: String,
        /// The stored count.
        output_bytes: i64,
    },
    /// A recorded tool call's arguments are not JSON, so the audit cannot read the command.
    #[error("agent run {agent_run_id:?} tool call {seq}: args_json is not JSON")]
    ToolArgs {
        /// The agent run holding the call.
        agent_run_id: String,
        /// The call's sequence number.
        seq: i64,
        /// The decoder's own account.
        #[source]
        source: serde_json::Error,
    },
    /// The run's agents together record more answer bytes than a `u64` holds, so
    /// no share can be computed.
    #[error("the agents of workflow run {workflow_run_id:?} record more bytes than a u64 holds")]
    ByteOverflow {
        /// The workflow run being audited.
        workflow_run_id: String,
    },
    /// The computed report is not one share per agent of the run. It is refused
    /// rather than recorded, because a stored report is read as the run's truth.
    #[error("the audit report of workflow run {workflow_run_id:?} is malformed")]
    Report {
        /// The workflow run being audited.
        workflow_run_id: String,
        /// The rule the report broke.
        #[source]
        source: AuditReportError,
    },
    /// The report did not encode.
    #[error("encode the audit report of workflow run {workflow_run_id:?}")]
    Encode {
        /// The workflow run being audited.
        workflow_run_id: String,
        /// The encoder's own account.
        #[source]
        source: serde_json::Error,
    },
    /// A drive ended on an error after its `run_started` append failed, so whether it ended the
    /// run cannot be decided. Refused rather than guessed: auditing would record a report for a
    /// run that may still be waiting, and skipping would leave a failed run unaudited.
    #[error(
        "workflow run {workflow_run_id:?} ended in error with its run_started append unconfirmed, \
         so whether the drive ended the run is unknown"
    )]
    StartUnknown {
        /// The workflow run the drive was driving.
        workflow_run_id: String,
    },
}

/// How one drive of a run ended, as the end-of-run audit reads it.
#[derive(Debug, Clone, Copy)]
pub enum DriveEnd<'a> {
    /// The drive returned the run's disposition.
    Returned(&'a RunReport),
    /// The drive returned an error.
    Errored {
        /// The run the drive was driving.
        run_id: &'a str,
        /// Whether this drive logged `run_started`, as the engine reported it.
        start: &'a RunStart,
    },
}

/// Audit the run a drive just ended, however it ended.
///
/// A returned disposition is audited as [`audit_finished_run`]. An error is audited when THIS
/// drive logged `run_started` — the engine then logged the run failed — and not when it was
/// refused before starting, because such a drive never ended the run.
///
/// # Errors
/// As [`audit_finished_run`]; [`RunAuditError::StartUnknown`] when the drive cannot say whether
/// it started the run. Nothing is recorded then.
pub async fn audit_drive_end(
    audit: &AuditDb,
    end: DriveEnd<'_>,
    workflow_id: &str,
    now_ms: i64,
) -> Result<Option<AuditReport>, RunAuditError> {
    match end {
        DriveEnd::Returned(report) => audit_finished_run(audit, report, workflow_id, now_ms).await,
        DriveEnd::Errored { run_id, start } => match start {
            RunStart::Started(_) => record(audit, run_id, workflow_id, now_ms).await.map(Some),
            RunStart::NotStarted => Ok(None),
            RunStart::Unknown => Err(RunAuditError::StartUnknown {
                workflow_run_id: run_id.to_owned(),
            }),
        },
    }
}

/// Audit `report`'s run if it reached a terminal disposition, recording the report in `audit`.
///
/// A run waiting at a gate has not finished, so it is not audited and `Ok(None)` is returned; the
/// drive that completes it audits it. A run is audited once: auditing it again is refused by
/// `audit.db`.
///
/// # Errors
/// [`RunAuditError`] naming the agent run or the store failure; nothing is recorded then.
pub async fn audit_finished_run(
    audit: &AuditDb,
    report: &RunReport,
    workflow_id: &str,
    now_ms: i64,
) -> Result<Option<AuditReport>, RunAuditError> {
    match report.status {
        RunStatus::Suspended => Ok(None),
        RunStatus::Completed | RunStatus::Failed | RunStatus::Cancelled => {
            record(audit, &report.run_id, workflow_id, now_ms)
                .await
                .map(Some)
        }
    }
}

/// Build `workflow_run_id`'s report from every agent it spawned and record it.
async fn record(
    audit: &AuditDb,
    workflow_run_id: &str,
    workflow_id: &str,
    now_ms: i64,
) -> Result<AuditReport, RunAuditError> {
    let agents = audit.runs_by_workflow_run(workflow_run_id, None).await?;
    let mut views = Vec::with_capacity(agents.items.len());
    for agent in agents.items {
        views.push(view(audit, workflow_run_id, agent).await?);
    }
    let produced = views
        .iter()
        .try_fold(0_u64, |sum, v| sum.checked_add(v.produced_bytes))
        .ok_or_else(|| RunAuditError::ByteOverflow {
            workflow_run_id: workflow_run_id.to_owned(),
        })?;
    let distinct_agents = views
        .iter()
        .map(|v| v.agent_id.as_str())
        .collect::<std::collections::HashSet<_>>()
        .len();
    let audited = audit_workflow(&views);
    audited
        .validate_partition(distinct_agents, produced)
        .map_err(|source| RunAuditError::Report {
            workflow_run_id: workflow_run_id.to_owned(),
            source,
        })?;
    let report_json = serde_json::to_string(&audited).map_err(|source| RunAuditError::Encode {
        workflow_run_id: workflow_run_id.to_owned(),
        source,
    })?;
    audit
        .record_workflow_audit(&WorkflowAudit {
            workflow_run_id: workflow_run_id.to_owned(),
            workflow_id: workflow_id.to_owned(),
            created_ms: now_ms,
            report_json,
        })
        .await?;
    Ok(audited)
}

/// One agent's footprint, as the deterministic audit layer reads it.
///
/// An agent's self-reported checks have no declared source, so none are claimed here and the
/// report surfaces no suspects.
async fn view(
    audit: &AuditDb,
    workflow_run_id: &str,
    agent: RunMeta,
) -> Result<AgentRunView, RunAuditError> {
    let stored = agent
        .output_bytes
        .ok_or_else(|| RunAuditError::NoOutputBytes {
            workflow_run_id: workflow_run_id.to_owned(),
            agent_run_id: agent.run_id.clone(),
        })?;
    let produced = u64::try_from(stored).map_err(|_| RunAuditError::NegativeOutputBytes {
        agent_run_id: agent.run_id.clone(),
        output_bytes: stored,
    })?;
    let calls = audit.tool_calls(&agent.run_id, None).await?;
    let mut tool_calls = Vec::with_capacity(calls.items.len());
    for call in calls.items {
        let args =
            serde_json::from_str(&call.args_json).map_err(|source| RunAuditError::ToolArgs {
                agent_run_id: agent.run_id.clone(),
                seq: call.seq,
                source,
            })?;
        tool_calls.push(ToolCallView {
            tool_name: call.tool_name,
            args,
            is_error: call.is_error,
        });
    }
    Ok(AgentRunView {
        agent_id: agent.agent_id,
        claimed: Vec::new(),
        tool_calls,
        produced_bytes: produced,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hylla_workflow::{AgentContribution, FailureTaxonomy};
    use serde_json::json;

    const WF_RUN: &str = "wf-run-audited";

    fn agent_run(run_id: &str, agent_id: &str, output_bytes: i64, started_ms: i64) -> RunMeta {
        RunMeta {
            run_id: run_id.to_owned(),
            workflow_id: Some("wf-def".to_owned()),
            agent_id: agent_id.to_owned(),
            run_kind: "enrichment".to_owned(),
            step_key: Some("fan".to_owned()),
            harness: "claude".to_owned(),
            model: "opus".to_owned(),
            started_ms,
            ended_ms: Some(started_ms + 10),
            outcome: "ok".to_owned(),
            usage_json: r#"{"in":1,"out":1}"#.to_owned(),
            transcript_xxh64: "deadbeef".to_owned(),
            applied_deny_json: None,
            failure_detail: None,
            workflow_run_id: Some(WF_RUN.to_owned()),
            output_bytes: Some(output_bytes),
        }
    }

    fn finished(status: RunStatus) -> RunReport {
        RunReport {
            run_id: WF_RUN.to_owned(),
            status,
            output: json!({}),
            content_hash: "0123456789abcdef".to_owned(),
            error: None,
            suspended: None,
        }
    }

    /// A real on-disk audit.db, reopened after the write so the row is read from
    /// the file rather than from a connection that wrote it.
    async fn store() -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir
            .path()
            .join("audit.db")
            .to_str()
            .expect("utf8 path")
            .to_owned();
        (dir, path)
    }

    async fn recorded(path: &str) -> Option<AuditReport> {
        AuditDb::open(path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("reopen")
            .workflow_audit(WF_RUN)
            .await
            .expect("read")
            .map(|row| serde_json::from_str(&row.report_json).expect("the report decodes"))
    }

    /// A fan-out spawns one agent id many times. The recorded report is one share
    /// per AGENT, summed over its runs, and it passes the report guard — including
    /// the full one a model-written report must pass.
    #[tokio::test]
    async fn an_agent_spawned_twice_is_recorded_as_one_share() {
        let (_dir, path) = store().await;
        let audit = AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("open");
        for meta in [
            agent_run("r-1", "summarizer-agent", 10, 1),
            agent_run("r-2", "summarizer-agent", 30, 2),
            agent_run("r-3", "concept-agent", 60, 3),
        ] {
            audit.promote(&meta, &[], &[]).await.expect("promote");
        }

        audit_finished_run(&audit, &finished(RunStatus::Completed), "wf-def", 99)
            .await
            .expect("audit")
            .expect("a completed run is audited");

        let report = recorded(&path).await.expect("the report was recorded");
        assert_eq!(
            report.contributions,
            vec![
                AgentContribution {
                    agent_id: "summarizer-agent".to_owned(),
                    pct: 40.0
                },
                AgentContribution {
                    agent_id: "concept-agent".to_owned(),
                    pct: 60.0
                },
            ]
        );
        report
            .validate(&FailureTaxonomy::mast_default().expect("taxonomy"), 2, 100)
            .expect("the recorded report is well formed");
    }

    /// Every terminal disposition is audited — a run that failed or was cancelled
    /// spent agents too — and a run waiting at a gate is not, because it has not
    /// finished.
    #[tokio::test]
    async fn every_finished_run_is_audited_and_a_waiting_one_is_not() {
        for status in [
            RunStatus::Completed,
            RunStatus::Failed,
            RunStatus::Cancelled,
        ] {
            let (_dir, path) = store().await;
            let audit = AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
                .await
                .expect("open");
            audit
                .promote(&agent_run("r-1", "summarizer-agent", 7, 1), &[], &[])
                .await
                .expect("promote");
            let returned = audit_finished_run(&audit, &finished(status), "wf-def", 99)
                .await
                .expect("audit");
            assert!(returned.is_some(), "{status:?} returned no report");
            assert_eq!(
                recorded(&path).await.map(|r| r.contributions.len()),
                Some(1),
                "a {status:?} run must be audited"
            );
        }

        let (_dir, path) = store().await;
        let audit = AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("open");
        audit
            .promote(&agent_run("r-1", "summarizer-agent", 7, 1), &[], &[])
            .await
            .expect("promote");
        assert_eq!(
            audit_finished_run(&audit, &finished(RunStatus::Suspended), "wf-def", 99)
                .await
                .expect("audit"),
            None
        );
        assert_eq!(recorded(&path).await, None, "a waiting run is not audited");
    }

    /// A drive that ended on an error is audited only on its own account of starting the run: a
    /// drive that started it ended it, one refused before starting did not, and one that cannot
    /// tell is refused loudly by name with nothing recorded — never skipped quietly.
    #[tokio::test]
    async fn an_errored_drive_is_audited_on_its_own_account_of_starting() {
        let started = RunStart::Started(hylla_workflow::EventId("started".to_owned()));
        for (start, audited) in [(RunStart::NotStarted, false), (started, true)] {
            let (_dir, path) = store().await;
            let audit = AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
                .await
                .expect("open");
            audit
                .promote(&agent_run("r-1", "summarizer-agent", 7, 1), &[], &[])
                .await
                .expect("promote");
            let end = DriveEnd::Errored {
                run_id: WF_RUN,
                start: &start,
            };
            let returned = audit_drive_end(&audit, end, "wf-def", 99)
                .await
                .expect("decidable");
            assert_eq!(returned.is_some(), audited, "{start:?}");
            assert_eq!(recorded(&path).await.is_some(), audited, "{start:?}");
        }

        let (_dir, path) = store().await;
        let audit = AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("open");
        audit
            .promote(&agent_run("r-1", "summarizer-agent", 7, 1), &[], &[])
            .await
            .expect("promote");
        let end = DriveEnd::Errored {
            run_id: WF_RUN,
            start: &RunStart::Unknown,
        };
        let err = audit_drive_end(&audit, end, "wf-def", 99)
            .await
            .expect_err("an undecidable end is refused");
        assert!(
            matches!(&err, RunAuditError::StartUnknown { workflow_run_id } if workflow_run_id == WF_RUN),
            "{err:?}"
        );
        assert!(err.to_string().contains(WF_RUN), "{err}");
        assert_eq!(recorded(&path).await, None, "nothing is recorded");
    }
}
