//! The core daemon's ingest ask, served for real on a socket in this process: the checks it
//! makes before anything runs, the one pool its ingests share, the stop a dropped connection
//! sends, and a panic that costs only its own ask.
//!
//! The runners here are small fakes of the pipeline. The one that leases a language server
//! leases `hylla_test_support`'s stand-in through the ingest host's pool, never a real server;
//! the host's drop at each test's end ends it.

use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread;
use std::time::Duration;

use hylla_core::{
    BUSY_CODE, IngestAsks, IngestHost, IngestJob, IngestRun, IngestRunner, NEEDS_A_KEY_CODE,
    NEEDS_A_KEY_WORDS,
};
use hylla_sessions::ingest::INGEST_PANICKED_CODE;
use hylla_sessions::proto::{self, Hello, Tag};
use hylla_sessions::serve::{ServeHook, Start, serve_with};
use hylla_sessions::{
    Config, Daemon, INGEST_BUILD, IngestAnswer, IngestAsk, IngestAskMode, PROTOCOL, ingest, list,
};

use crate::ingest_host::{Place, keep};

/// The failure bound of every wait. A passing test never waits this long.
const BOUND: Duration = Duration::from_secs(10);

/// The build the asks here name: not the daemon's own, which runs them all the same.
const BUILD: &str = "0.0.7-test";

fn socket_dir() -> tempfile::TempDir {
    // Short: a unix socket path is capped near 104 bytes on macOS.
    tempfile::Builder::new()
        .prefix("ci")
        .tempdir()
        .expect("tempdir")
}

fn ask(artifact_id: &str) -> IngestAsk {
    IngestAsk {
        build: BUILD.into(),
        repo: "/abs/repo".into(),
        artifact_id: artifact_id.into(),
        branch: "main".into(),
        data_root: "/abs/data".into(),
        mode: IngestAskMode::Structural,
        artifact_type: "code".into(),
        prompt_profile: "p".into(),
        ..IngestAsk::default()
    }
}

fn code_of(answer: &IngestAnswer) -> &str {
    match answer {
        IngestAnswer::Refused { code, .. } | IngestAnswer::Failed { code, .. } => code,
        IngestAnswer::Done { .. } => "done",
        IngestAnswer::Cancelled { .. } => "cancelled",
    }
}

/// A daemon bound on a socket in `dir` and served on a thread of its own, with an ingest host
/// whose handler runs `runner`. The host is given back: dropping it, at the test's end, ends
/// the servers its pool started. A daemon served in a process has no way to be stopped, so its
/// thread ends with this test's own process; it starts no process of its own.
fn serving(dir: &Path, runner: Arc<dyn IngestRunner>) -> (IngestHost, std::path::PathBuf) {
    serving_saying(dir, runner, |_| {})
}

/// [`serving`], with the handler's log lines given to `say`.
fn serving_saying(
    dir: &Path,
    runner: Arc<dyn IngestRunner>,
    say: fn(&str),
) -> (IngestHost, std::path::PathBuf) {
    let socket = dir.join("s.sock");
    let daemon = Daemon::bind(Config {
        socket: socket.clone(),
        client_write_timeout: BOUND,
        open_timeout: BOUND,
        input_timeout: BOUND,
        relaunch: None,
    })
    .expect("bind a daemon");
    let host = IngestHost::start(None, |_| {}, Box::new(|_| {})).expect("an ingest host");
    let handler = IngestAsks::new(&host, runner, say).into_handler();
    let (set, was_set) = mpsc::channel();
    let hook = ServeHook::new(move |context| {
        // WHY: the receiver is gone only once the check has already failed.
        let _ = set.send(context.ingest_slot().answer_with(handler).is_ok());
        None
    });
    let served = socket.clone();
    thread::spawn(move || {
        // WHY: a daemon that stops serving fails the check that talks to it.
        let _ = serve_with(daemon, &served, Start::Serve, Some(hook));
    });
    assert_eq!(was_set.recv_timeout(BOUND), Ok(true), "no handler was set");
    (host, socket)
}

/// Leases the stand-in server for one source folder, says its pids and whether it was warm,
/// and releases it to the pool.
struct Leasing(Arc<Place>);

impl IngestRunner for Leasing {
    fn run(&self, job: IngestJob) -> IngestRun {
        let place = Arc::clone(&self.0);
        Box::pin(async move {
            let lease = place
                .lease_git(&job.pool, "repo", keep(Duration::from_secs(600)))
                .await;
            let (pids, reused) = (lease.server_pids(), lease.reused());
            assert!(
                lease.release().await.is_empty(),
                "a server failed to go back"
            );
            IngestAnswer::Done {
                report: serde_json::json!({"pids": pids, "reused": reused}),
            }
        })
    }
}

/// Two asks on one daemon: it fails when the second starts its own server rather than reusing
/// the first's, which the pids and `reused()` show.
#[test]
fn two_asks_on_one_daemon_reuse_one_server() {
    let dir = socket_dir();
    let (host, socket) = serving(dir.path(), Arc::new(Leasing(Arc::new(Place::new()))));
    let mut reports = Vec::new();
    for _ in 0..2 {
        match ingest(&socket, &ask("a"), BOUND, |_| {})
            .expect("an answer")
            .answer
        {
            IngestAnswer::Done { report } => reports.push(report),
            other => panic!("not done: {other:?}"),
        }
    }
    assert_eq!(reports[0]["reused"], false, "{reports:?}");
    assert_eq!(reports[1]["reused"], true, "{reports:?}");
    assert_eq!(reports[0]["pids"], reports[1]["pids"], "{reports:?}");
    assert!(
        reports[0]["pids"]
            .as_array()
            .is_some_and(|pids| !pids.is_empty()),
        "{reports:?}"
    );
    drop(host);
}

/// Says when it starts, then waits for the stop, and says whether the cancel token was latched
/// by then. An ask for `a` waits; any other is done at once.
struct Waiting {
    started: Mutex<mpsc::Sender<()>>,
    cancelled: Mutex<mpsc::Sender<bool>>,
}

impl IngestRunner for Waiting {
    fn run(&self, mut job: IngestJob) -> IngestRun {
        if job.ask.artifact_id != "a" {
            return Box::pin(async {
                IngestAnswer::Done {
                    report: serde_json::Value::Null,
                }
            });
        }
        let started = self
            .started
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let cancelled = self
            .cancelled
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        Box::pin(async move {
            // WHY: the receiver is gone only once the check has already failed.
            let _ = started.send(());
            let stopped = job.stopped.changed().await.is_ok();
            let _ = cancelled.send(stopped && job.cancel.is_cancelled());
            IngestAnswer::Cancelled {
                words: "stopped".into(),
            }
        })
    }
}

/// It fails when an asker that leaves mid-ingest does not latch the ingest's cancel token, or
/// when a second ask for the same artifact and branch runs beside the first instead of being
/// refused; an ask for another artifact, the control, runs meanwhile.
#[test]
fn a_dropped_connection_cancels_the_ingest() {
    let dir = socket_dir();
    let (started_tx, started) = mpsc::channel();
    let (cancelled_tx, cancelled) = mpsc::channel();
    let (host, socket) = serving(
        dir.path(),
        Arc::new(Waiting {
            started: Mutex::new(started_tx),
            cancelled: Mutex::new(cancelled_tx),
        }),
    );
    let mut stream = UnixStream::connect(&socket).expect("connect");
    proto::write_json(&mut stream, Tag::Hello, &Hello { protocol: PROTOCOL }).expect("hello");
    proto::write_json(&mut stream, Tag::IngestAsk, &ask("a")).expect("the ask");
    started.recv_timeout(BOUND).expect("the ingest started");

    let again = ingest(&socket, &ask("a"), BOUND, |_| {})
        .expect("an answer")
        .answer;
    assert_eq!(code_of(&again), BUSY_CODE, "{again:?}");
    let other = ingest(&socket, &ask("b"), BOUND, |_| {})
        .expect("an answer")
        .answer;
    assert_eq!(code_of(&other), "done", "{other:?}");

    drop(stream);
    assert_eq!(cancelled.recv_timeout(BOUND), Ok(true));
    drop(host);
}

/// Panics on an ask for `bad`; answers any other at once.
struct Panicking;

impl IngestRunner for Panicking {
    fn run(&self, job: IngestJob) -> IngestRun {
        Box::pin(async move {
            assert!(job.ask.artifact_id != "bad", "the ingest's own panic");
            IngestAnswer::Done {
                report: serde_json::Value::Null,
            }
        })
    }
}

/// It fails when a panic in the ingest leaves its asker with no answer or with anything but
/// the panic's failure, when it takes the daemon down, or when it leaves its artifact busy.
#[test]
fn a_panicking_ingest_answers_an_error_and_the_daemon_lives() {
    let dir = socket_dir();
    let (host, socket) = serving(dir.path(), Arc::new(Panicking));
    let cases = [
        ("bad", INGEST_PANICKED_CODE),
        ("bad", INGEST_PANICKED_CODE),
        ("good", "done"),
    ];
    for (artifact_id, code) in cases {
        let got = ingest(&socket, &ask(artifact_id), BOUND, |_| {})
            .expect("an answer")
            .answer;
        assert_eq!(code_of(&got), code, "{artifact_id}: {got:?}");
        list(&socket, BOUND).expect("the daemon serves on");
    }
    drop(host);
}

/// Counts the asks it runs and answers each at once.
#[derive(Default)]
struct Counting(AtomicUsize);

impl IngestRunner for Counting {
    fn run(&self, _job: IngestJob) -> IngestRun {
        self.0.fetch_add(1, Ordering::SeqCst);
        Box::pin(async {
            IngestAnswer::Done {
                report: serde_json::Value::Null,
            }
        })
    }
}

/// It fails when an ask from an older or a newer build is refused or does not run, when its
/// answer does not name the daemon's build, or when the line a command prints names no build
/// difference for it; the ask from the daemon's own build, the control, runs and gives no line.
#[test]
fn an_ask_from_another_build_runs_and_names_the_daemons_build() {
    let dir = socket_dir();
    let runner = Arc::new(Counting::default());
    let (host, socket) = serving(dir.path(), Arc::clone(&runner) as Arc<dyn IngestRunner>);
    for build in ["0.0.6-test", "0.0.8-test", INGEST_BUILD] {
        let sent = IngestAsk {
            build: build.into(),
            ..ask("a")
        };
        let before = runner.0.load(Ordering::SeqCst);
        let got = ingest(&socket, &sent, BOUND, |_| {}).expect("an answer");
        let ran = runner.0.load(Ordering::SeqCst) > before;
        assert!(ran && code_of(&got.answer) == "done", "{build}: {got:?}");
        assert_eq!(got.build.as_deref(), Some(INGEST_BUILD), "{build}");
        let line = got.other_build_line(build);
        if build == INGEST_BUILD {
            assert_eq!(line, None, "{build}");
        } else {
            let line = line.unwrap_or_default();
            assert!(
                line.contains(&format!("build {INGEST_BUILD}"))
                    && line.contains(&format!("this command is build {build}")),
                "{build}: {line}"
            );
        }
    }
    drop(host);
}

/// The lines the handler of [`a_differing_build_is_logged_only_when_its_ask_runs`] logs. Only that
/// test gives its handler [`say`].
static SAID: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn say(line: &str) {
    SAID.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(line.to_owned());
}

fn said() -> Vec<String> {
    SAID.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// It fails when an ask from another build that runs logs no line, or more than one, or a line
/// that does not name both builds, or one whose client build is not cut to 64 characters with
/// its newline escaped; or when such an ask refused as busy logs a line.
#[test]
fn a_differing_build_is_logged_only_when_its_ask_runs() {
    let dir = socket_dir();
    let (started_tx, started) = mpsc::channel();
    let (cancelled_tx, cancelled) = mpsc::channel();
    let (host, socket) = serving_saying(
        dir.path(),
        Arc::new(Waiting {
            started: Mutex::new(started_tx),
            cancelled: Mutex::new(cancelled_tx),
        }),
        say,
    );
    let forged = format!("0.0.7\nhylla-core: forged {}TAIL", "x".repeat(60));
    let runs = IngestAsk {
        build: forged.clone(),
        ..ask("a")
    };
    let mut stream = UnixStream::connect(&socket).expect("connect");
    proto::write_json(&mut stream, Tag::Hello, &Hello { protocol: PROTOCOL }).expect("hello");
    proto::write_json(&mut stream, Tag::IngestAsk, &runs).expect("the ask");
    started.recv_timeout(BOUND).expect("the ingest started");
    let lines = said();
    assert_eq!(lines.len(), 1, "{lines:?}");
    let client: String = forged
        .chars()
        .take(64)
        .collect::<String>()
        .replace('\n', "\\n");
    assert!(
        lines[0].contains(&format!("from build {client},"))
            && lines[0].contains(&format!("this daemon's build {INGEST_BUILD}"))
            && !lines[0].contains('\n')
            && !lines[0].contains("TAIL"),
        "{lines:?}"
    );

    let busy = ingest(&socket, &runs, BOUND, |_| {})
        .expect("an answer")
        .answer;
    assert_eq!(code_of(&busy), BUSY_CODE, "{busy:?}");
    assert_eq!(said().len(), 1, "{:?}", said());

    drop(stream);
    assert_eq!(cancelled.recv_timeout(BOUND), Ok(true));
    drop(host);
}

/// It fails when an ask whose ingest needs the embedding key runs, or is refused with anything
/// but the plain words that send it to the client; the structural ask, the control, runs.
#[test]
fn an_ask_that_needs_a_key_is_refused_plainly() {
    let dir = socket_dir();
    let runner = Arc::new(Counting::default());
    let (host, socket) = serving(dir.path(), Arc::clone(&runner) as Arc<dyn IngestRunner>);
    let cases = [
        (IngestAskMode::Embeddings, true),
        (IngestAskMode::Full, true),
        (IngestAskMode::Structural, false),
    ];
    for (mode, refused) in cases {
        let sent = IngestAsk { mode, ..ask("a") };
        let before = runner.0.load(Ordering::SeqCst);
        let got = ingest(&socket, &sent, BOUND, |_| {})
            .expect("an answer")
            .answer;
        let ran = runner.0.load(Ordering::SeqCst) > before;
        if refused {
            assert!(!ran, "{mode:?}: it ran");
            assert_eq!(
                got,
                IngestAnswer::Refused {
                    code: NEEDS_A_KEY_CODE.into(),
                    words: NEEDS_A_KEY_WORDS.into(),
                },
                "{mode:?}"
            );
        } else {
            assert!(ran && code_of(&got) == "done", "{mode:?}: {got:?}");
        }
    }
    assert!(NEEDS_A_KEY_WORDS.contains("run this ingest in the client itself"));
    drop(host);
}
