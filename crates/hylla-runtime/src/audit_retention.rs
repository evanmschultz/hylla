//! The core's audit retention: once at the core's start and then once a day, it prunes
//! `audit.db` by the declared `audit.retention_days`, and `audit.db` journals each pass in
//! `gc_log`.
//!
//! The timer keeps open runs. It prunes a closed run with its tool calls and contributions once
//! its end is older than the window. Workflow audit reports age from when they were written;
//! stored model calls age from their start. A model call's bodies go sooner, at
//! [`MODEL_CALL_COMPACT_AFTER`] when that is shorter than the
//! window, else one day before the call itself goes ([`model_call_retention`]). The word
//! `"forever"` prunes nothing, and its journal line says so.
//!
//! Each pass reads the declaration again, so a changed row counts from the next pass. It reads
//! the shipped definitions and the `audit` row of `settings.db`, no other row and never the
//! environment: a daemon that took over has an empty one, and a broken row of another component
//! must not stop retention. It never makes a file: with no `settings.db` the shipped window
//! holds, and with no `audit.db` there is nothing to prune. Both files open under the shipped
//! write policy, since its row is not read.
//!
//! The piece reads no clock. Each call is given its time by the host, so a test drives the passes
//! with the times it builds. A tick that runs no pass gives no note, so it writes no line. A pass
//! that fails is reported by the host once and tried again after [`RETRY_AFTER`]; the day
//! counts from the last pass that succeeded.
//!
//! [`MODEL_CALL_COMPACT_AFTER`]: crate::audit_retention::MODEL_CALL_COMPACT_AFTER
//! [`model_call_retention`]: crate::audit_retention::model_call_retention
//! [`RETRY_AFTER`]: crate::audit_retention::RETRY_AFTER

use std::fmt;
use std::io;
use std::num::NonZeroU64;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hylla_audit::{
    AuditDb, AuditError, GcReport, ModelCallGcReport, ModelCallRetention, Retention,
};
use hylla_config::{
    AUDIT_ROW, AuditRetentionDays, Cascade, ConfigError, DataDirs, Provenance, Resolved,
    ResolvedPath, component_layer, push_shipped_defaults, resolve_audit_retention_days,
    resolve_storage_write_contention,
};
use hylla_settings::{OpenLockBudget, SettingsDb, SettingsError, declared_lock_policy};

use crate::core_host::{CoreRegistry, PieceOutcome};

/// The name the piece registers under.
pub const AUDIT_RETENTION_PIECE: &str = "audit-retention";

/// The time between two passes that succeed.
pub const PASS_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

/// The time after a failed pass before the next try: soon enough that a fixed declaration or a
/// freed lock counts the same hour, far enough apart that a lasting fault writes few lines.
pub const RETRY_AFTER: Duration = Duration::from_secs(10 * 60);

/// How long a stored model call keeps its request and response bodies when the window is
/// longer: the bodies are most of a call's bytes, and a week covers reading a recent call again.
pub const MODEL_CALL_COMPACT_AFTER: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// One day of the declared window.
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// The model call retention of a window of `days`: a call goes whole after the window, and its
/// bodies at [`MODEL_CALL_COMPACT_AFTER`] when that is shorter, else one day before the call. A
/// window of one day has no day to spare, so its bodies go one millisecond before the call.
#[must_use]
pub fn model_call_retention(days: NonZeroU64) -> ModelCallRetention {
    let window = Duration::from_secs(days.get().saturating_mul(DAY.as_secs()));
    let compact_after = if MODEL_CALL_COMPACT_AFTER < window {
        MODEL_CALL_COMPACT_AFTER
    } else if window > DAY {
        window - DAY
    } else {
        window - Duration::from_millis(1)
    };
    ModelCallRetention {
        compact_after,
        delete_after: Some(window),
    }
}

/// What one pass found, as the piece's note gives it to the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RetentionPass {
    /// The pass pruned `audit.db` by the declared window and journalled it.
    Pruned {
        /// The window in days, with the layer that declared it.
        retention_days: Resolved<NonZeroU64>,
        /// The runs, tool calls and workflow audit reports the pass removed.
        report: GcReport,
        /// The model calls the pass removed, and those whose bodies it removed.
        model_calls: ModelCallGcReport,
    },
    /// The window is `"forever"`: the pass pruned nothing and journalled that.
    KeptForever {
        /// The layer that declared `"forever"`.
        provenance: Provenance,
    },
    /// No `audit.db` exists, so the pass had nothing to prune and made no file.
    NoAuditDb {
        /// The window, with the layer that declared it.
        retention_days: Resolved<AuditRetentionDays>,
    },
}

impl fmt::Display for RetentionPass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pruned {
                retention_days,
                report,
                model_calls,
            } => write!(
                f,
                "retention_days={} ({}) pruned_runs={} pruned_calls={} pruned_workflow_audits={} \
                 pruned_model_calls={} compacted_model_calls={}",
                retention_days.value,
                retention_days.provenance,
                report.pruned_runs,
                report.pruned_calls,
                report.pruned_workflow_audits,
                model_calls.pruned_model_calls,
                model_calls.compacted_model_calls
            ),
            Self::KeptForever { provenance } => write!(
                f,
                "retention_days=forever ({provenance}) nothing pruned; journalled"
            ),
            Self::NoAuditDb { retention_days } => write!(
                f,
                "retention_days={} ({}) no audit.db; nothing to prune",
                retention_days.value, retention_days.provenance
            ),
        }
    }
}

/// Why a pass did not prune.
#[derive(Debug, thiserror::Error)]
pub enum AuditRetentionError {
    /// The declaration does not resolve, or names a refused value.
    #[error("the declaration: {0}")]
    Declaration(#[from] ConfigError),
    /// `settings.db` could not be opened or read.
    #[error("settings.db: {0}")]
    Settings(#[from] SettingsError),
    /// `audit.db` could not be opened or pruned.
    #[error("audit.db: {0}")]
    Audit(#[from] AuditError),
    /// Whether a database file exists could not be told.
    #[error("{path}: {source}")]
    Probe {
        /// The file.
        path: String,
        /// Why.
        source: io::Error,
    },
    /// The host's time is not one `audit.db` can store.
    #[error("the time {0:?} is before 1970 or past what a millisecond count holds")]
    Time(SystemTime),
}

/// When the last passes ran.
#[derive(Debug, Clone, Copy, Default)]
struct Passes {
    /// When the last pass that succeeded began.
    succeeded: Option<SystemTime>,
    /// When the last pass failed, if it failed after the last success.
    failed: Option<SystemTime>,
}

/// The core's audit retention over one data root.
pub struct AuditRetention {
    settings_db: ResolvedPath,
    audit_db: ResolvedPath,
    passes: Mutex<Passes>,
}

impl AuditRetention {
    /// The retention of the databases under `dirs`'s root.
    #[must_use]
    pub fn in_data_root(dirs: &DataDirs) -> Self {
        Self {
            settings_db: dirs.settings_db.clone(),
            audit_db: dirs.audit_db(),
            passes: Mutex::new(Passes::default()),
        }
    }

    /// Registers the pass at the core's start and on each tick.
    pub fn register(self: Arc<Self>, registry: &mut CoreRegistry) {
        let at_start = Arc::clone(&self);
        registry.on_start_noting(AUDIT_RETENTION_PIECE, move |now| {
            let piece = Arc::clone(&at_start);
            async move { piece.pass(now).await }
        });
        registry.on_tick_noting(AUDIT_RETENTION_PIECE, move |now| {
            let piece = Arc::clone(&self);
            async move { piece.tick(now).await }
        });
    }

    /// Runs a pass when one is due, else asks to be woken when it is. After a failed pass the
    /// next is due [`RETRY_AFTER`] later; else a day after the last that succeeded. A time
    /// before the one a pass was given means the wall clock went back: a pass runs.
    async fn tick(&self, now: SystemTime) -> Result<PieceOutcome, AuditRetentionError> {
        let passes = *self.passes.lock().unwrap_or_else(PoisonError::into_inner);
        let due = match passes.failed {
            Some(failed) => later_than(failed, RETRY_AFTER, now),
            None => passes
                .succeeded
                .and_then(|succeeded| later_than(succeeded, PASS_INTERVAL, now)),
        };
        if let Some(due) = due {
            return Ok(Some(due).into());
        }
        self.pass(now).await
    }

    /// One pass at `now`. The host never calls the piece again while a call of it runs, so the
    /// time is kept once the pass ends: as the last success, or as the failure that sets the
    /// retry.
    async fn pass(&self, now: SystemTime) -> Result<PieceOutcome, AuditRetentionError> {
        let found = self.prune(now).await;
        let mut passes = self.passes.lock().unwrap_or_else(PoisonError::into_inner);
        match found {
            Ok(found) => {
                *passes = Passes {
                    succeeded: Some(now),
                    failed: None,
                };
                Ok(PieceOutcome::noted(now.checked_add(PASS_INTERVAL), found))
            }
            Err(error) => {
                passes.failed = Some(now);
                Err(error)
            }
        }
    }

    async fn prune(&self, now: SystemTime) -> Result<RetentionPass, AuditRetentionError> {
        let now_ms = now
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|since| i64::try_from(since.as_millis()).ok())
            .ok_or(AuditRetentionError::Time(now))?;
        let cascade = self.declared().await?;
        let retention_days = resolve_audit_retention_days(&cascade)?;
        if !exists(&self.audit_db)? {
            return Ok(RetentionPass::NoAuditDb { retention_days });
        }
        let db = AuditDb::open(&self.audit_db.path, declared_lock_policy(&cascade)?).await?;
        let Resolved { value, provenance } = retention_days;
        match value {
            AuditRetentionDays::Forever => {
                db.gc_scheduled(Retention::Forever, now_ms).await?;
                Ok(RetentionPass::KeptForever { provenance })
            }
            AuditRetentionDays::Days(days) => {
                let window = Duration::from_secs(days.get().saturating_mul(DAY.as_secs()));
                let report = db.gc_scheduled(Retention::Window(window), now_ms).await?;
                let model_calls = db
                    .gc_model_calls(model_call_retention(days), now_ms)
                    .await?;
                Ok(RetentionPass::Pruned {
                    retention_days: Resolved {
                        value: days,
                        provenance,
                    },
                    report,
                    model_calls,
                })
            }
        }
    }

    /// The shipped definitions under the `audit` row of `settings.db`, when it has one. The file
    /// opens under the shipped write policy.
    async fn declared(&self) -> Result<Cascade, AuditRetentionError> {
        let mut cascade = Cascade::new();
        push_shipped_defaults(&mut cascade)?;
        if exists(&self.settings_db)? {
            let budget =
                OpenLockBudget::from_declared(&resolve_storage_write_contention(&cascade)?)?;
            let settings =
                SettingsDb::open_existing_with_lock_budget(&self.settings_db.path, budget).await?;
            if let Some(row) = settings.setting_get(AUDIT_ROW).await? {
                cascade.push(component_layer([(row.key, row.value)])?);
            }
        }
        Ok(cascade)
    }
}

/// `since` plus `by`, when `now` is at or after `since` and before that time.
fn later_than(since: SystemTime, by: Duration, now: SystemTime) -> Option<SystemTime> {
    Some(since)
        .filter(|since| *since <= now)
        .and_then(|since| since.checked_add(by))
        .filter(|due| now < *due)
}

fn exists(file: &ResolvedPath) -> Result<bool, AuditRetentionError> {
    file.path
        .as_std_path()
        .try_exists()
        .map_err(|source| AuditRetentionError::Probe {
            path: file.path.to_string(),
            source,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn days(n: u64) -> NonZeroU64 {
        NonZeroU64::new(n).expect("not zero")
    }

    /// Bodies go at the compiled week when the window is longer, else a day before the call;
    /// a one-day window keeps them to a millisecond before the call. The call goes at the
    /// window.
    #[test]
    fn a_model_call_keeps_its_bodies_a_week_or_a_day_less_than_the_window() {
        let ms = Duration::from_millis;
        for (window_days, compact_after) in [
            (1, DAY - ms(1)),
            (2, DAY),
            (7, DAY * 6),
            (8, DAY * 7),
            (30, DAY * 7),
        ] {
            let got = model_call_retention(days(window_days));
            assert_eq!(
                got,
                ModelCallRetention {
                    compact_after,
                    delete_after: Some(DAY * u32::try_from(window_days).expect("small")),
                },
                "{window_days} days"
            );
        }
    }

    /// The note's line names the window, the layer that set it and each count.
    #[test]
    fn the_note_line_names_the_window_its_layer_and_the_counts() {
        let row = Provenance::Settings("audit".into());
        for (pass, line) in [
            (
                RetentionPass::Pruned {
                    retention_days: Resolved {
                        value: days(7),
                        provenance: row.clone(),
                    },
                    report: GcReport {
                        pruned_runs: 2,
                        pruned_calls: 5,
                        pruned_workflow_audits: 1,
                    },
                    model_calls: ModelCallGcReport {
                        compacted_model_calls: 4,
                        pruned_model_calls: 3,
                    },
                },
                "retention_days=7 (settings:audit) pruned_runs=2 pruned_calls=5 \
                 pruned_workflow_audits=1 pruned_model_calls=3 compacted_model_calls=4",
            ),
            (
                RetentionPass::KeptForever {
                    provenance: row.clone(),
                },
                "retention_days=forever (settings:audit) nothing pruned; journalled",
            ),
            (
                RetentionPass::NoAuditDb {
                    retention_days: Resolved {
                        value: AuditRetentionDays::Days(days(7)),
                        provenance: row,
                    },
                },
                "retention_days=7 (settings:audit) no audit.db; nothing to prune",
            ),
        ] {
            assert_eq!(pass.to_string(), line);
        }
    }
}
