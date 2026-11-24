//! The daemon's entries with the core's host, and the hook that starts the host.

use std::ffi::OsString;
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hylla_runtime::core_host::{
    CallKind, CoreHost, CoreRegistry, ForkLock, HostConfig, HostLimits, HostReport, SystemClock,
};
use hylla_sessions::serve::{Kept, ServeHook, Start, app_entry_with, main_from_with};

/// The longest the host sleeps when no piece asked for a time. It bounds how late a tick comes
/// after the machine wakes from sleep.
const LONGEST_SLEEP: Duration = Duration::from_secs(60);

/// How long one call runs before the log says it is overdue: room for a start-up pass over a
/// large data folder, short enough that a stuck call shows within minutes.
const PIECE_LIMIT: Duration = Duration::from_secs(120);

/// How long the host's own thread waits for its tasks after a stop. The daemon never waits on it.
const SHUTDOWN_LIMIT: Duration = Duration::from_secs(2);

/// The host's limits in the daemon.
const LIMITS: HostLimits = HostLimits {
    longest_sleep: LONGEST_SLEEP,
    piece_limit: PIECE_LIMIT,
    shutdown_limit: SHUTDOWN_LIMIT,
};

/// The start of every line the host writes to the daemon's log.
const LINE_START: &str = "hylla-core: host";

/// The most characters of a report a log line keeps, so one piece's long words cannot flood the
/// daemon's log.
const LINE_CAP: usize = 1000;

/// The daemon's command line with the core's host: [`hylla_sessions::serve::main_from`], with
/// [`core_hook`] run before the daemon serves.
///
/// Only this crate's tests call it yet. The installed daemon keeps the terminal daemon's own entry
/// until the developer has seen the panic measure.
pub fn main_from(args: impl IntoIterator<Item = OsString>) -> ExitCode {
    main_from_with(args, Some(core_hook()))
}

/// An app's entry with the core's host: [`hylla_sessions::serve::app_entry`], with
/// [`core_hook`] run before the daemon serves.
///
/// Only this crate's tests call it yet. The installed app keeps the terminal daemon's own entry
/// until the developer has seen the panic measure.
pub fn app_entry(argv: &[OsString]) -> Option<ExitCode> {
    app_entry_with(argv, Some(core_hook()))
}

/// The hook that starts the core's host inside the daemon. What it keeps is the host's handle;
/// dropping that tells the host to stop and does not wait.
#[must_use]
pub fn core_hook() -> ServeHook {
    core_hook_with(LIMITS)
}

/// [`core_hook`] with the host's limits given, so a test can give limits the host refuses.
#[doc(hidden)]
#[must_use]
pub fn core_hook_with(limits: HostLimits) -> ServeHook {
    ServeHook::new(move |context| {
        kept_host(
            context.start(),
            context.fork_lock(),
            context.log_sink(),
            limits,
        )
    })
}

/// Starts the core's host in a daemon that came in by `start` and whose forks hold
/// `fork_lock`. The host writes one line to `sink` for each thing it reports.
///
/// The kept value is the host's handle, a [`CoreHost`]. Dropping it tells the host to stop and
/// returns at once, as a kept value's drop must. A host that cannot start is one line to `sink`
/// and nothing kept, so the daemon serves without it.
#[doc(hidden)]
#[must_use]
pub fn kept_host(
    start: Start,
    fork_lock: &'static Mutex<()>,
    sink: fn(&str),
    limits: HostLimits,
) -> Option<Kept> {
    let config = HostConfig {
        limits,
        clock: Arc::new(SystemClock),
        report: Box::new(move |report| {
            if let Some(line) = report_line(start, &report) {
                sink(&line);
            }
        }),
        fork_lock: ForkLock::over(fork_lock),
    };
    match CoreHost::spawn(registry(), config) {
        Ok(host) => {
            let kept: Kept = Box::new(host);
            Some(kept)
        }
        Err(error) => {
            sink(&format!(
                "{LINE_START} did not start; serving without it: {error}"
            ));
            None
        }
    }
}

/// The pieces the core's host runs. None yet: each piece of the core registers here.
fn registry() -> CoreRegistry {
    CoreRegistry::new()
}

/// The one line the daemon's log gets for `report`, from a daemon that came in by `start`, or
/// none for a wake, which each call's own line already dates.
/// A line break in a piece's own words becomes a space, so each report stays one line, and the
/// report is cut at [`LINE_CAP`] characters.
fn report_line(start: Start, report: &HostReport) -> Option<String> {
    let said = match report {
        HostReport::Started { at } => {
            format!(
                "started; start={} at_ms={}",
                start_label(start),
                millis(*at)
            )
        }
        HostReport::Woke { .. } => return None,
        HostReport::Ran {
            piece,
            call,
            wake_at: Some(at),
        } => format!(
            "{piece} {} ran; wake at_ms={}",
            call_label(*call),
            millis(*at)
        ),
        HostReport::Ran {
            piece,
            call,
            wake_at: None,
        } => format!("{piece} {} ran; no wake asked", call_label(*call)),
        HostReport::Noted { piece, call, note } => {
            format!("{piece} {} noted: {}", call_label(*call), note.line())
        }
        HostReport::Failed { piece, call, error } => {
            format!("{piece} {} failed: {error}", call_label(*call))
        }
        HostReport::Panicked {
            piece,
            call,
            message,
        } => format!(
            "{piece} {} panicked: {}",
            call_label(*call),
            message.as_deref().unwrap_or("no message")
        ),
        HostReport::Overdue {
            piece,
            call,
            called_at,
        } => format!(
            "{piece} {} overdue; called at_ms={}",
            call_label(*call),
            millis(*called_at)
        ),
        HostReport::Stopped => "stopped".to_owned(),
    };
    let said = said.replace(['\n', '\r'], " ");
    let said = match said.char_indices().nth(LINE_CAP) {
        Some((end, _)) => format!("{} [cut]", &said[..end]),
        None => said,
    };
    Some(format!("{LINE_START} {said}"))
}

fn start_label(start: Start) -> &'static str {
    match start {
        Start::Serve => "serve",
        Start::Import => "import",
    }
}

fn call_label(call: CallKind) -> &'static str {
    match call {
        CallKind::Start => "start",
        CallKind::Tick => "tick",
    }
}

/// Milliseconds since the Unix epoch; a time before it is 0.
fn millis(at: SystemTime) -> u128 {
    at.duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_report_is_one_line_that_names_the_host() {
        let line = report_line(
            Start::Import,
            &HostReport::Panicked {
                piece: "scan",
                call: CallKind::Tick,
                message: Some("first\nsecond\r\nthird".to_owned()),
            },
        );

        assert_eq!(
            line.as_deref(),
            Some("hylla-core: host scan tick panicked: first second  third")
        );
    }

    #[test]
    fn a_wake_writes_no_line() {
        let at = UNIX_EPOCH + Duration::from_millis(1_234);

        assert_eq!(report_line(Start::Serve, &HostReport::Woke { at }), None);
    }

    #[test]
    fn a_long_report_is_cut_at_the_cap_and_says_so() {
        let line = report_line(
            Start::Serve,
            &HostReport::Panicked {
                piece: "scan",
                call: CallKind::Tick,
                message: Some("é".repeat(5_000)),
            },
        )
        .expect("a panic is a line");

        assert!(line.ends_with(" [cut]"), "{line}");
        let kept = "hylla-core: host ".chars().count() + LINE_CAP + " [cut]".chars().count();
        assert_eq!(line.chars().count(), kept);
    }

    #[test]
    fn the_started_line_names_how_the_daemon_came_in() {
        let at = UNIX_EPOCH + Duration::from_millis(1_234);

        let served = report_line(Start::Serve, &HostReport::Started { at });
        let taken = report_line(Start::Import, &HostReport::Started { at });

        assert_eq!(
            served.as_deref(),
            Some("hylla-core: host started; start=serve at_ms=1234")
        );
        assert_eq!(
            taken.as_deref(),
            Some("hylla-core: host started; start=import at_ms=1234")
        );
    }
}
