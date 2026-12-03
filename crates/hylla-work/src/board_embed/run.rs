//! Runs the board embedding worker for a host until the host stops it.
//!
//! The worker is stopped from outside its turn: the turn in flight is
//! dropped, then the lease is given up. Dropping a turn is safe because each
//! store write is one transaction, a release matches its own owner and epoch
//! only (or, for a claim cut off before its answer, its own owner alone), and
//! a dropped model call counts no try. The worker's own timer is
//! never cut short: a model call it ends early fails as that request's, and
//! the worker's charge rule may then charge the piece a try for a timeout
//! the provider never had in full.

use std::future::Future;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use hylla_board_embed::Turn;
use hylla_config::{Cascade, DataDirs};
use hylla_settings::{SettingsDb, SettingsError};
use hylla_storage_sqlite::BoardEmbedClock;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use super::{
    CascadeSource, CurrentCascade, DeclaredEmbedders, EmbedSettingsError, EmbedderSource,
    board_embed_worker, worker_settings,
};
use crate::{WorkError, WorkGraph};

/// Wall time in milliseconds since the UNIX epoch. The lease is shared by
/// every process on the board file, so every worker must read one clock.
#[must_use]
pub fn wall_clock() -> BoardEmbedClock {
    Arc::new(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| {
                i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
            })
    })
}

/// Why a worker could not start.
#[derive(Debug, thiserror::Error)]
pub enum BoardEmbedStartError {
    #[error("the board embedding settings: {0}")]
    Settings(#[from] SettingsError),
    #[error(transparent)]
    Limits(#[from] EmbedSettingsError),
    #[error("the board file: {0}")]
    Work(#[from] WorkError),
}

/// Runs a worker over `graph` until `stop` completes, then gives its lease
/// up. The `board.catchup` and `board.embed` rows are read once, here, and
/// never written: the host seeds them with its other shipped rows before it
/// starts a worker. A turn's trouble is said on stderr and never ends the
/// run; a release that fails is said too, and the lease then ends on its
/// own.
///
/// # Errors
/// A settings row is absent or cannot be read, their values cannot drive a
/// worker, or the graph has no board file.
pub async fn run_board_embed<E: EmbedderSource>(
    graph: Arc<WorkGraph>,
    settings: SettingsDb,
    cascades: Arc<dyn CascadeSource>,
    embedders: E,
    clock: BoardEmbedClock,
    stop: impl Future<Output = ()> + Send,
) -> Result<(), BoardEmbedStartError> {
    let limits = worker_settings(
        &settings.require_board_catchup().await?,
        &settings.require_board_embed().await?,
    )?;
    let (mut worker, _requests) =
        board_embed_worker(graph, settings, cascades, embedders, clock, limits)?;
    let mut log = TurnLog::default();
    let ended = tokio::select! {
        released = worker.run(|turn| {
            log.say(turn);
            true
        }) => Some(released),
        () = stop => None,
    };
    let released = match ended {
        Some(released) => released,
        None => worker.stop().await,
    };
    if let Err(e) = released {
        eprintln!("hylla: board embedding could not give its lease up; it ends on its own: {e}");
    }
    Ok(())
}

/// What the run says on stderr. A turn is said only when it differs from
/// the last one said, so a cause that lasts is one line, not one a turn. A
/// turn that did its work forgets the last line, so a cause that comes back
/// is said again.
#[derive(Default)]
struct TurnLog {
    last: Option<String>,
}

impl TurnLog {
    fn say(&mut self, turn: &Turn) {
        if let Some(line) = self.line(turn) {
            eprintln!("{line}");
        }
    }

    /// The line for `turn`, or `None` for a turn that needs no word or says
    /// what was said last.
    fn line(&mut self, turn: &Turn) -> Option<String> {
        let line = match turn {
            Turn::PortError { message } => {
                format!("hylla: board embedding: a turn failed: {message}")
            }
            Turn::Refused(refused) => {
                format!("hylla: board embedding: the store refused a turn ({refused:?})")
            }
            Turn::Stopped { reason } => format!("hylla: board embedding waits: {reason}"),
            Turn::Paused { reason, .. } => format!("hylla: board embedding is paused: {reason}"),
            Turn::NoKey { .. } => "hylla: board embedding waits for its provider's key".to_owned(),
            Turn::Unusable { reason } => format!("hylla: board embedding waits: {reason}"),
            Turn::NoLease {
                owner,
                lease_until_ms,
            } => return self.no_lease(owner.as_deref(), *lease_until_ms),
            Turn::Published { .. }
            | Turn::Closed { .. }
            | Turn::Filled { .. }
            | Turn::Idle { .. } => {
                self.last = None;
                return None;
            }
            _ => return None,
        };
        if self.last.as_deref() == Some(line.as_str()) {
            return None;
        }
        self.last = Some(line.clone());
        Some(line)
    }

    /// The line for a claim a live lease refused, another worker's or this
    /// worker's own older one. Its holder renews, so the lease's end moves: only a new holder is said again.
    fn no_lease(&mut self, owner: Option<&str>, lease_until_ms: Option<i64>) -> Option<String> {
        let said = format!("no lease: {owner:?}");
        if self.last.as_deref() == Some(said.as_str()) {
            return None;
        }
        self.last = Some(said);
        let until = lease_until_ms.map_or_else(
            || "an unknown time".to_owned(),
            |until| format!("{until} ms after the UNIX epoch"),
        );
        Some(format!(
            "hylla: board embedding waits for the lease: {} holds it until {until}",
            owner.unwrap_or("an unknown owner")
        ))
    }
}

/// A worker running on its own task.
pub struct BoardEmbedTask {
    stop: oneshot::Sender<()>,
    task: JoinHandle<()>,
}

impl BoardEmbedTask {
    /// Stops the worker and waits until its lease is given up.
    pub async fn stop(self) {
        // A send fails only when the task has already ended.
        let _ = self.stop.send(());
        if let Err(e) = self.task.await {
            eprintln!("hylla: the board embedding worker ended badly: {e}");
        }
    }
}

/// Starts a worker over the board file `dirs` names, on its own handle,
/// reading the model declarations as `host` laid under `settings`. It never
/// fails the caller: a worker that cannot start says why on stderr.
#[must_use]
pub fn spawn_board_embed(dirs: DataDirs, host: Cascade, settings: SettingsDb) -> BoardEmbedTask {
    let (stop, stopped) = oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        let stopped = async move {
            let _ = stopped.await;
        };
        if let Err(e) = start(&dirs, host, settings, stopped).await {
            eprintln!("hylla: the board embedding worker did not start: {e}");
        }
    });
    BoardEmbedTask { stop, task }
}

async fn start(
    dirs: &DataDirs,
    host: Cascade,
    settings: SettingsDb,
    stop: impl Future<Output = ()> + Send,
) -> Result<(), BoardEmbedStartError> {
    let graph = Arc::new(WorkGraph::open(dirs, &host).await?);
    let cascades = Arc::new(CurrentCascade::new(settings.clone(), host));
    run_board_embed(
        graph,
        settings,
        cascades,
        DeclaredEmbedders,
        wall_clock(),
        stop,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cause_that_lasts_is_said_once_and_a_new_one_is_said() {
        let mut log = TurnLog::default();
        let waits = |reason: &str| Turn::Stopped {
            reason: reason.to_owned(),
        };

        assert!(log.line(&waits("no index")).is_some());
        assert_eq!(log.line(&waits("no index")), None, "the same cause");
        assert_eq!(log.line(&waits("no index")), None, "still the same cause");
        assert!(log.line(&waits("too wide")).is_some(), "a new reason");
        assert!(
            log.line(&Turn::NoKey { wait_ms: 10 }).is_some(),
            "a new kind"
        );
    }

    #[test]
    fn a_lasting_no_lease_is_said_once_with_its_holder_and_its_end() {
        let mut log = TurnLog::default();
        let no_lease = |owner: &str, until: i64| Turn::NoLease {
            owner: Some(owner.to_owned()),
            lease_until_ms: Some(until),
        };

        let first = log.line(&no_lease("w1", 1_000)).expect("said");
        assert!(first.contains("w1") && first.contains("1000"), "{first}");
        assert_eq!(log.line(&no_lease("w1", 1_000)), None, "the same lease");
        assert_eq!(
            log.line(&no_lease("w1", 2_000)),
            None,
            "renewed by its holder"
        );
        let next = log.line(&no_lease("w2", 3_000)).expect("a new holder");
        assert!(next.contains("w2") && next.contains("3000"), "{next}");
        assert_eq!(log.line(&Turn::Idle { wait_ms: 10 }), None);
        assert!(
            log.line(&no_lease("w2", 3_000)).is_some(),
            "said again after a quiet turn"
        );
    }

    #[test]
    fn a_cause_that_comes_back_after_a_quiet_turn_is_said_again() {
        let mut log = TurnLog::default();
        let no_key = Turn::NoKey { wait_ms: 10 };
        let published = Turn::Published {
            embedded: 1,
            too_long: 0,
            changed: 0,
            not_queued: 0,
            held: 0,
            gone: 0,
            withdrawn: 0,
            failed: 0,
        };

        assert!(log.line(&no_key).is_some());
        assert_eq!(log.line(&published), None, "progress is quiet");
        assert!(log.line(&no_key).is_some(), "the key is gone again");
        assert_eq!(log.line(&Turn::Idle { wait_ms: 10 }), None);
        assert!(log.line(&no_key).is_some(), "gone again after an idle turn");
    }
}
