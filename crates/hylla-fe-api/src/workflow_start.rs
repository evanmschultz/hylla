//! The developer starts a DECLARED workflow from the host's own surface.
//!
//! AUTHORITY IS UNCHANGED HERE. The capability is PRESENTED, never minted: DL-186 keeps minting on
//! the CLI, because T1's unforgeability rests on a spawned agent having no tool that reaches the
//! minting surface. A mint on an HTTP port would be reachable by anything on the machine that can
//! make a request, so this module offers none and a host must not add one beside it.
//!
//! The run id is the GRANT's, read off the admission the token binds — never a value this surface
//! chooses, so a caller cannot start a run under an identity nobody granted.

use std::sync::Arc;

use hylla_audit::AuditDb;
use hylla_config::{Cascade, ConfigError, DataDirs};
/// Re-exported so a host branches on the runtime's refusal without a second dep edge to it.
pub use hylla_runtime::run::DeclaredRunError;
use hylla_runtime::run::{DeclaredRunHost, run_declared};
use hylla_settings::SettingsDb;
use hylla_work::Author;
use hylla_workflow::RunStatus;

use crate::dto::{WorkflowStartOutcome, WorkflowStartRequest};

/// Why a start was refused. Every refusal names what it refused, and none carries the presented
/// capability: an error type travels into logs and `Debug` dumps that a live credential must not.
#[derive(Debug, thiserror::Error)]
pub enum WorkflowStartError {
    /// A field the start cannot proceed without arrived blank. Named, so the caller learns which.
    #[error("{field} must not be blank")]
    BlankField {
        /// The blank field's wire name.
        field: &'static str,
    },
    /// A declaration the drive needs is absent or invalid; the error names its key.
    #[error(transparent)]
    Config(Arc<ConfigError>),
    /// The runtime refused the start, or the drive itself failed.
    #[error(transparent)]
    Run(Box<DeclaredRunError>),
}

/// The host's runner for developer-started workflows.
pub struct WorkflowStarter {
    host: DeclaredRunHost,
    /// Why every start would fail on a run bound, `None` when none would. Resolved at
    /// construction because a cascade's layers are fixed when it is built, so the start-time value
    /// is the same; shared because every refused start returns it. The policy root is a settings
    /// row that can change while the host lives, so it is read per start instead.
    undeclared: Option<Arc<ConfigError>>,
}

impl WorkflowStarter {
    /// Binds the host's stores. `author` authors the board rows a started run projects.
    #[must_use]
    pub fn new(
        settings: SettingsDb,
        audit: AuditDb,
        dirs: DataDirs,
        cascade: Cascade,
        author: Author,
    ) -> Self {
        // Not a refusal to construct: a host nobody starts a run on needs neither declaration.
        let undeclared = hylla_config::resolve_workflow_run_bounds(&cascade)
            .err()
            .map(Arc::new);
        Self {
            host: DeclaredRunHost::new(settings, audit, dirs, cascade, author),
            undeclared,
        }
    }

    /// Admits `req.capability` and drives the workflow it names until that run completes, fails, or
    /// suspends at a declared gate.
    ///
    /// Blank fields and an absent declaration are refused BEFORE admission, so a start that cannot
    /// succeed touches no state.
    ///
    /// # Errors
    /// [`WorkflowStartError`] naming the refusal. A run that was driven and FAILED is an `Ok`
    /// outcome carrying that disposition, never an `Err`.
    pub async fn start(
        &self,
        req: WorkflowStartRequest,
    ) -> Result<WorkflowStartOutcome, WorkflowStartError> {
        for (field, value) in [
            ("workflow_id", &req.workflow_id),
            ("artifact_id", &req.artifact_id),
            ("branch", &req.branch),
            ("capability", &req.capability),
        ] {
            if value.trim().is_empty() {
                return Err(WorkflowStartError::BlankField { field });
            }
        }
        if let Some(undeclared) = &self.undeclared {
            return Err(WorkflowStartError::Config(undeclared.clone()));
        }
        self.host
            .policy_root()
            .await
            .map_err(|e| WorkflowStartError::Run(Box::new(e.into())))?
            .map_err(|e| WorkflowStartError::Config(Arc::new(e)))?;

        let report = run_declared(
            &self.host,
            &req.capability,
            &req.workflow_id,
            &req.artifact_id,
            &req.branch,
            req.snapshot,
            req.hook_seed,
        )
        .await
        .map_err(|e| WorkflowStartError::Run(Box::new(e)))?;

        Ok(WorkflowStartOutcome {
            run_id: report.run_id,
            status: run_status_wire(report.status).to_owned(),
            error: report.error,
            waiting_step: report.suspended.map(|gate| gate.step_key),
        })
    }
}

/// The ONE spelling of a run's disposition on the wire, shared by every surface that reports one:
/// two copies could drift, and a client branching on the string would then be right for one
/// surface and wrong for the other.
pub(crate) fn run_status_wire(status: RunStatus) -> &'static str {
    match status {
        RunStatus::Completed => "completed",
        RunStatus::Failed => "failed",
        RunStatus::Cancelled => "cancelled",
        RunStatus::Suspended => "suspended",
    }
}
