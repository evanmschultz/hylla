//! No quit asks the person anything, in the real app: Cmd-Q, the menu's Quit,
//! the Dock's Quit, closing the window, and the Mac's own shutdown, restart
//! and logout. Each is sent the way AppKit sends it (`src/wdio_native.rs`),
//! and each must end the app with no dialog shown, leaving the terminal
//! service and its shell running. The page saves before a person's quit: a
//! sidebar choice made the moment before is there at the next launch. The
//! Mac's own quit waits for no page.
//!
//! The file keeps the name the gate's filters know it by.
//!
//! Opt-in, as every real-app suite is: it opens a window, and it needs a
//! binary that embeds the front end. `#[ignore]`d, so a default run reports it
//! SKIPPED; asked for with `--run-ignored` and no binary, it fails as NOT RUN.

#![cfg(target_os = "macos")]

use crate::real_app;

use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::SocketAddr;
use std::path::Path;
use std::time::{Duration, Instant};

use real_app::RealApp;

const ASK: Duration = Duration::from_secs(2);

/// Longer than the page may take over its saves before it quits anyway.
const QUIT_WITHIN: Duration = Duration::from_secs(30);

fn short_dir(prefix: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(prefix)
        .tempdir()
        .expect("tempdir")
}

struct QuitFixture {
    data: std::path::PathBuf,
    home: std::path::PathBuf,
    released: bool,
}

impl QuitFixture {
    fn new() -> Self {
        let data = short_dir("qa");
        let home = short_dir("qh");
        Self {
            data: data.keep(),
            home: home.keep(),
            released: false,
        }
    }

    fn launch_with<'a, T>(&'a self, launch: impl FnOnce(&'a Path, &'a Path) -> T) -> T {
        launch(&self.data, &self.home)
    }

    fn lock_path(&self) -> std::path::PathBuf {
        let mut path = self
            .data
            .join(hylla_config::TERMINAL_SESSIONS_SOCKET)
            .into_os_string();
        path.push(".lock");
        path.into()
    }

    /// Ends the daemon of a launch before the app is launched again on this
    /// data dir, with the proof [`Self::finish_with`] asks for, and clears
    /// that launch's proof, so the next launch's daemon is proved by its own.
    /// A relaunch puts a new file at the wrapper's daemon program, and the app
    /// moves a daemon still running the older file to it, as after an update:
    /// the daemon it moves to is started by the one it replaces, never by a
    /// launch, and no launch proof could name it.
    fn between_launches(
        &self,
        checked_exit: impl FnOnce(&Path) -> Result<(), String>,
    ) -> Result<(), String> {
        let _lock = self.exit_and_lock(checked_exit)?;
        std::fs::remove_file(self.data.join("quit-daemon.birth"))
            .map_err(|e| format!("clear the first launch's proof: {e}"))
    }

    /// Proves the launch's daemon ended, then takes the daemon's lock: exit of
    /// the original instance alone does not rule out a successor serving this
    /// fixture. The caller holds the lock while it removes what it must.
    fn exit_and_lock(
        &self,
        checked_exit: impl FnOnce(&Path) -> Result<(), String>,
    ) -> Result<std::fs::File, String> {
        checked_exit(&self.data)?;
        let lock =
            std::fs::File::open(self.lock_path()).map_err(|e| format!("open daemon lock: {e}"))?;
        lock.try_lock()
            .map_err(|e| format!("successor not ruled out: {e}"))?;
        Ok(lock)
    }

    fn finish(self, checked_exit: impl FnOnce(&Path) -> Result<(), String>) -> Result<(), String> {
        self.finish_with(checked_exit, || {})
    }

    fn finish_with(
        mut self,
        checked_exit: impl FnOnce(&Path) -> Result<(), String>,
        release_bundle: impl FnOnce(),
    ) -> Result<(), String> {
        // Kept until both removals finish.
        let _lock = self.exit_and_lock(checked_exit)?;
        release_bundle();
        std::fs::remove_dir_all(&self.home)
            .map_err(|e| format!("remove HOME {}: {e}", self.home.display()))?;
        std::fs::remove_dir_all(&self.data).map_err(|e| {
            format!(
                "removed HOME {}; failed to remove data {}: {e}",
                self.home.display(),
                self.data.display()
            )
        })?;
        self.released = true;
        Ok(())
    }
}

impl Drop for QuitFixture {
    fn drop(&mut self) {
        if !self.released {
            for (label, path) in [("HOME", &self.home), ("data", &self.data)] {
                let state = match path.try_exists() {
                    Ok(true) => "present",
                    Ok(false) => "absent",
                    Err(_) => "unknown",
                };
                eprintln!(
                    "quit fixture cleanup incomplete; {label} {}: {state}",
                    path.display()
                );
            }
        }
    }
}

fn stop_daemon(data: &Path) -> Result<(), String> {
    use real_app::background::{instance_present, signal_token, token_of, Signal, Token};
    let ambiguous = data
        .join("quit-daemon.ambiguous")
        .try_exists()
        .map_err(|e| e.to_string())?;
    if ambiguous {
        return Err("multiple daemon births".into());
    }
    let bytes: [u8; 32] = std::fs::read(data.join("quit-daemon.birth"))
        .map_err(|e| e.to_string())?
        .try_into()
        .map_err(|_| "incomplete birth record")?;
    let birth = Token(std::array::from_fn(|i| {
        u32::from_ne_bytes(bytes[4 * i..4 * i + 4].try_into().unwrap())
    }));
    let socket = data.join(hylla_config::TERMINAL_SESSIONS_SOCKET);
    let serving =
        hylla_sessions::identify(&socket, ASK).map_err(|_| "cannot identify serving daemon")?;
    let deadline = Instant::now() + Duration::from_secs(10);
    verified_exit(
        birth,
        serving.pid,
        token_of(serving.pid),
        || signal_token(&birth, Signal::Term),
        || instance_present(&birth),
        || {
            if Instant::now() >= deadline {
                false
            } else {
                std::thread::sleep(Duration::from_millis(50));
                true
            }
        },
    )
}

use real_app::background::Token;

fn verified_exit(
    birth: Token,
    serving: u32,
    observed: Option<Token>,
    term: impl FnOnce() -> std::io::Result<bool>,
    mut present: impl FnMut() -> std::io::Result<bool>,
    mut wait: impl FnMut() -> bool,
) -> Result<(), String> {
    if serving <= 1 || serving != birth.pid() || observed != Some(birth) {
        return Err("serving daemon does not match launch proof".into());
    }
    if !term().map_err(|e| e.to_string())? {
        return Err("daemon changed before TERM".into());
    }
    while present().map_err(|e| e.to_string())? {
        if !wait() {
            return Err("daemon exit timed out".into());
        }
    }
    Ok(())
}

const SYNTHETIC: Token = Token([0, 0, 0, 0, 0, 42, 0, 17]);

#[test]
fn quit_fixture_retains_home_and_data_on_identity_refusal() {
    for observed in [None, Some(Token([0, 0, 0, 0, 0, 42, 0, 18]))] {
        let fixture = QuitFixture::new();
        let (home, data) = (fixture.home.clone(), fixture.data.clone());
        let refused = fixture.finish(|_| {
            verified_exit(
                SYNTHETIC,
                42,
                observed,
                || panic!("unverified signal"),
                || panic!("unverified wait"),
                || false,
            )
        });
        let retained = (home.is_dir(), data.is_dir());
        for p in [home, data] {
            if p.is_dir() {
                std::fs::remove_dir(p).unwrap();
            }
        }
        assert_eq!(
            refused.unwrap_err(),
            "serving daemon does not match launch proof"
        );
        assert_eq!(retained, (true, true));
    }
    let fixture = QuitFixture::new();
    let home = fixture.home.clone();
    let data = fixture.data.clone();
    let refused = std::panic::catch_unwind(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("runtime");
        runtime.block_on(async move {
            fixture
                .launch_with(|_, _| async {
                    tokio::task::yield_now().await;
                    real_app::background::require_launch_executable(
                        "synthetic",
                        42,
                        Path::new("other"),
                        Path::new("expected"),
                    );
                })
                .await;
        });
    })
    .expect_err("mismatched executable must refuse the launch");
    let retained = (home.is_dir(), data.is_dir());
    for path in [&home, &data] {
        if path.is_dir() {
            std::fs::remove_dir(path).expect("clean retained test directory");
        }
    }
    assert!(refused
        .downcast_ref::<String>()
        .is_some_and(|s| s.contains("refusing")));
    assert_eq!(
        retained,
        (true, true),
        "identity refusal must retain (HOME, data)"
    );
    let fixture = QuitFixture::new();
    let (home, data) = (fixture.home.clone(), fixture.data.clone());
    assert!(fixture.finish(stop_daemon).is_err(), "missing birth proof");
    let retained = (home.is_dir(), data.is_dir());
    for p in [home, data] {
        if p.is_dir() {
            std::fs::remove_dir(p).unwrap();
        }
    }
    assert_eq!(retained, (true, true));
}

#[test]
fn quit_fixture_cleans_on_confirmed_exit() {
    let fixture = QuitFixture::new();
    let (home, data) = (fixture.home.clone(), fixture.data.clone());
    let lock = std::fs::File::create(fixture.lock_path()).unwrap();
    lock.try_lock().unwrap();
    drop(lock);
    let mut observations = [true, false].into_iter();
    fixture
        .finish(|_| {
            verified_exit(
                SYNTHETIC,
                42,
                Some(SYNTHETIC),
                || Ok(true),
                || Ok(observations.next().unwrap()),
                || true,
            )
        })
        .expect("confirmed exit releases directories");
    assert!(!home.exists() && !data.exists());
}

#[test]
fn quit_fixture_retains_when_successor_holds_lock() {
    let fixture = QuitFixture::new();
    let (home, data) = (fixture.home.clone(), fixture.data.clone());
    let successor = std::fs::File::create(fixture.lock_path()).unwrap();
    successor.try_lock().unwrap();
    let refused = fixture.finish_with(
        |_| {
            verified_exit(
                SYNTHETIC,
                42,
                Some(SYNTHETIC),
                || Ok(true),
                || Ok(false),
                || false,
            )
        },
        || panic!("must not release bundle while successor holds lock"),
    );
    let retained = (home.is_dir(), data.is_dir());
    drop(successor);
    for p in [home, data] {
        if p.is_dir() {
            std::fs::remove_dir_all(p).unwrap();
        }
    }
    assert!(refused.unwrap_err().contains("successor not ruled out"));
    assert_eq!(retained, (true, true));
}

/// Between two launches the fixture clears only the first launch's proof, and
/// only once that launch's daemon has ended and no successor holds its lock.
#[test]
fn quit_fixture_between_launches_clears_only_a_proved_exit() {
    struct Case {
        name: &'static str,
        exit: Result<(), &'static str>,
        lock_held: bool,
        birth: bool,
        error: Option<&'static str>,
        birth_after: bool,
    }
    let cases = [
        Case {
            name: "exit proved, lock free",
            exit: Ok(()),
            lock_held: false,
            birth: true,
            error: None,
            birth_after: false,
        },
        Case {
            name: "a successor holds the lock",
            exit: Ok(()),
            lock_held: true,
            birth: true,
            error: Some("successor not ruled out"),
            birth_after: true,
        },
        Case {
            name: "exit not proved",
            exit: Err("daemon exit timed out"),
            lock_held: true,
            birth: true,
            error: Some("daemon exit timed out"),
            birth_after: true,
        },
        Case {
            name: "no first launch's proof",
            exit: Ok(()),
            lock_held: false,
            birth: false,
            error: Some("clear the first launch's proof"),
            birth_after: false,
        },
    ];
    for case in cases {
        let fixture = QuitFixture::new();
        let (home, data) = (fixture.home.clone(), fixture.data.clone());
        let birth = data.join("quit-daemon.birth");
        let lock = std::fs::File::create(fixture.lock_path()).unwrap();
        if case.lock_held {
            lock.try_lock().unwrap();
        } else {
            drop(lock);
        }
        if case.birth {
            std::fs::write(&birth, b"proof").unwrap();
        }
        let result = fixture.between_launches(|_| case.exit.map_err(str::to_owned));
        let state = (birth.exists(), home.is_dir(), data.is_dir());
        drop(fixture);
        for p in [home, data] {
            if p.is_dir() {
                std::fs::remove_dir_all(p).unwrap();
            }
        }
        match case.error {
            None => assert_eq!(result, Ok(()), "{}", case.name),
            Some(error) => assert!(
                result.as_ref().is_err_and(|e| e.starts_with(error)),
                "{}: {result:?}",
                case.name
            ),
        }
        assert_eq!(state, (case.birth_after, true, true), "{}", case.name);
    }
}

#[test]
fn quit_fixture_retains_on_exit_timeout() {
    let fixture = QuitFixture::new();
    let (home, data) = (fixture.home.clone(), fixture.data.clone());
    assert_eq!(
        fixture
            .finish(|_| verified_exit(
                SYNTHETIC,
                42,
                Some(SYNTHETIC),
                || Ok(true),
                || Ok(true),
                || false
            ))
            .unwrap_err(),
        "daemon exit timed out"
    );
    let retained = (home.is_dir(), data.is_dir());
    for p in [home, data] {
        if p.is_dir() {
            std::fs::remove_dir(p).unwrap();
        }
    }
    assert_eq!(retained, (true, true));
}

/// An instance that has ended but is not yet reaped is a zombie: it has no
/// task, so its identity cannot be read, while `kill(pid, 0)` still succeeds.
/// It has ended all the same, and a fixture waiting for its exit must say so.
#[test]
fn an_ended_unreaped_instance_is_absent() {
    use real_app::background::{instance_present, token_of};
    /// Kills and reaps the child when the test ends, a failed assertion too.
    struct Reaped(std::process::Child);
    impl Drop for Reaped {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let mut child = Reaped(
        std::process::Command::new("/bin/cat")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("start cat"),
    );
    let pid = child.0.id();
    let token = token_of(pid).expect("a live child's token");
    assert!(instance_present(&token).expect("a live child is readable"));
    drop(child.0.stdin.take());
    // SAFETY: `info` is a whole siginfo_t on this stack, written by the call.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    // Waits for cat's exit and leaves it unreaped.
    // SAFETY: `pid` is this test's own child and `info` is writable.
    let waited = unsafe {
        libc::waitid(
            libc::P_PID,
            pid as libc::id_t,
            &mut info,
            libc::WEXITED | libc::WNOWAIT,
        )
    };
    assert_eq!(waited, 0, "waitid: {}", std::io::Error::last_os_error());
    let unreaped = instance_present(&token).map_err(|e| e.to_string());
    child.0.wait().expect("reap cat");
    let reaped = instance_present(&token).map_err(|e| e.to_string());
    assert_eq!((unreaped, reaped), (Ok(false), Ok(false)));
}

/// What a second read of a pid's identity says of the instance a token
/// names, once the first read failed and the pid still answers.
#[test]
fn a_second_identity_read_settles_a_reused_pid() {
    use real_app::background::present_by_reread;
    for (case, now, expected) in [
        ("the same lifetime", Some(SYNTHETIC), Some(true)),
        (
            "another lifetime at the pid",
            Some(Token([0, 0, 0, 0, 0, 42, 0, 18])),
            Some(false),
        ),
        ("still unreadable", None, None),
    ] {
        assert_eq!(present_by_reread(&SYNTHETIC, now), expected, "{case}");
    }
}

/// What the process table says of a pid whose identity cannot be read.
#[test]
fn an_unreadable_pid_is_judged_by_its_process_state() {
    use real_app::background::present_by_stat;
    for (stat, expected) in [
        ("", Some(false)),
        ("\n", Some(false)),
        ("Z\n", Some(false)),
        ("Z+\n", Some(false)),
        ("RE\n", Some(true)),
        ("SEs\n", Some(true)),
        ("Ss\n", None),
        ("R+\n", None),
        ("U\n", None),
    ] {
        assert_eq!(present_by_stat(stat), expected, "ps said {stat:?}");
    }
}

fn socket_address(socket: &Path) -> std::io::Result<SocketAddr> {
    let bytes = socket.as_os_str().as_bytes().len();
    println!("terminal socket pathname: {bytes} bytes");
    SocketAddr::from_pathname(socket).map_err(|error| {
        std::io::Error::new(
            error.kind(),
            format!("terminal socket pathname ({bytes} bytes): {error}"),
        )
    })
}

#[test]
fn short_socket_pathname_is_accepted() {
    let data = short_dir("qa");
    let socket = data.path().join(hylla_config::TERMINAL_SESSIONS_SOCKET);
    assert!(socket_address(&socket).is_ok());
}

#[test]
fn reconstructed_long_socket_pathname_is_rejected() {
    let socket = Path::new("/Volumes/HyllaBuild")
        .join("x".repeat(104))
        .join("qa123456")
        .join(hylla_config::TERMINAL_SESSIONS_SOCKET);
    let error = socket_address(&socket).expect_err("an overlong socket pathname must fail");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    assert!(error
        .to_string()
        .contains(&format!("{} bytes", socket.as_os_str().as_bytes().len())));
}

fn alive(pid: u32) -> bool {
    // SAFETY: signal 0 only asks whether the pid exists.
    unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
}

/// Any dialog the page shows now that asks the person something.
const DIALOG: &str = "const done = arguments[arguments.length - 1];
  const dialog = document.querySelector('[role=\"alertdialog\"]');
  done({ asked: !!dialog, says: dialog?.textContent ?? null });";

/// Waits until the page holds every quit for its saves: a quit sent before
/// then goes through with nothing saved, and proves nothing of the page.
async fn armed(app: &RealApp) {
    app.until_ok(
        "the page to hold a quit for its saves",
        Duration::from_secs(60),
        "const done = arguments[arguments.length - 1];
         done({ ok: document.documentElement.dataset.quitGuard === 'armed' });",
    )
    .await;
}

/// Sends `input` through AppKit and does not wait for its report: a quit
/// ends the app, and its WebDriver with it, which the caller reads from the
/// pid.
async fn send(app: &RealApp, input: serde_json::Value, report: &Path) -> Result<(), String> {
    let asked = app
        .try_run_async_with(
            "const done = arguments[arguments.length - 1];
             window.__TAURI_INTERNALS__.invoke('plugin:event|emit',
               { event: 'wdio-native-input', payload: { input: arguments[0], report: arguments[1] } })
               .then(() => done({ ok: true }), (e) => done({ ok: false, error: String(e) }));",
            serde_json::json!([input, report.display().to_string()]),
        )
        .await?;
    if asked["ok"] == true {
        Ok(())
    } else {
        Err(format!("the input was not sent: {asked}"))
    }
}

/// Sends `input` and waits for the app to end by itself. An error says why
/// it did not: the page showed a dialog, or the app still runs.
async fn quits_unasked(
    app: &RealApp,
    pid: u32,
    what: &str,
    input: serde_json::Value,
    report: &Path,
) -> Result<(), String> {
    // A report left from an earlier input would be read as this one's.
    let _ = std::fs::remove_file(report);
    let sent = send(app, input, report).await;
    let deadline = Instant::now() + QUIT_WITHIN;
    loop {
        // Read from the pid: a WebDriver that stopped answering says nothing
        // on its own about whether the app ended.
        if !alive(pid) {
            return Ok(());
        }
        // A page on its way out may not answer; only a dialog it shows counts.
        let seen = app.try_run_async_with(DIALOG, serde_json::json!([])).await;
        if let Ok(seen) = &seen {
            if seen["asked"] == true {
                return Err(format!("{what}: the quit showed a dialog: {seen}"));
            }
        }
        if Instant::now() >= deadline {
            let said = std::fs::read_to_string(report).unwrap_or_else(|e| format!("<{e}>"));
            return Err(format!(
                "{what}: the app still runs {QUIT_WITHIN:?} after the quit; sending said \
                 {sent:?}, the page said {seen:?}, AppKit said {said}"
            ));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Keeps the page's own quit (`app_quit`) from ever reaching the app, at the
/// page's IPC. A quit the app holds for the page then never ends the app, as
/// this build has no bound on the hold; only a quit that waits for no page
/// does. The control: a call sent through the same IPC is counted, so a page
/// whose calls go another way fails here and not by passing.
const PAGE_NEVER_QUITS: &str = "const done = arguments[arguments.length - 1];
  const internals = window.__TAURI_INTERNALS__;
  const original = window.fetch.bind(window);
  const url = (cmd) => internals.convertFileSrc(cmd, 'ipc');
  window.__quitHeld = { seen: 0, quits: 0 };
  window.fetch = (input, options) => {
    if (input === url('app_quit_guard_ready')) window.__quitHeld.seen++;
    if (input === url('app_quit')) {
      window.__quitHeld.quits++;
      return new Promise(() => {});
    }
    return original(input, options);
  };
  internals.invoke('app_quit_guard_ready').then(
    () => done({ ok: window.__quitHeld.seen === 1, seen: window.__quitHeld.seen }),
    (e) => done({ ok: false, error: String(e) }));";

/// Opens a terminal, quits with `input`, and needs the app gone with no
/// dialog shown and the terminal service and its shell still running.
async fn quits_keeping_the_shells(what: &str, input: serde_json::Value) {
    quits_keeping_the_shells_with(what, input, None).await;
}

/// [`quits_keeping_the_shells`], running `before` in the page just before
/// the quit is sent; it must answer `ok`.
async fn quits_keeping_the_shells_with(what: &str, input: serde_json::Value, before: Option<&str>) {
    let bin = real_app::wdio_bin(what);
    let fixture = QuitFixture::new();
    let data = fixture.data.as_path();
    let socket = data.join(hylla_config::TERMINAL_SESSIONS_SOCKET);
    socket_address(&socket)
        .expect("validate the terminal socket pathname before launching the app");
    println!("{what}: fresh launch starting");
    let app = fixture
        .launch_with(|data, home| RealApp::launch_quit(&bin, data, home))
        .await;
    let pid = app.app.pid.expect("the app's pid");
    open_terminal(&app).await;
    let started = Instant::now();
    let within = Duration::from_secs(90);
    let mut observations = std::collections::VecDeque::new();
    let mut previous = None;
    let mut dropped = 0usize;
    let shell = loop {
        let listed = hylla_sessions::list(&socket, ASK);
        // Never format Listed or an error payload: both can carry private text.
        let state = match &listed {
            Ok(entries) => {
                let mut safe: Vec<_> = entries
                    .iter()
                    .map(|entry| {
                        (
                            entry.pid,
                            entry.session.starts_with("desktop-"),
                            entry.exited.map(|exit| (exit.code, exit.signal)),
                        )
                    })
                    .collect();
                safe.sort_unstable();
                let omitted = safe.len().saturating_sub(32);
                safe.truncate(32);
                format!("ok: (pid, desktop, exited(code, signal))={safe:?}; omitted={omitted}")
            }
            Err(error) => match error {
                hylla_sessions::ClientError::DaemonNotRunning { source, .. } => {
                    format!(
                        "DaemonNotRunning: {:?}, os={:?}",
                        source.kind(),
                        source.raw_os_error()
                    )
                }
                hylla_sessions::ClientError::NoReply { .. } => "NoReply".to_owned(),
                hylla_sessions::ClientError::DaemonGone(_) => "DaemonGone".to_owned(),
                hylla_sessions::ClientError::ProtocolMismatch {
                    daemon,
                    client,
                    pid,
                } => {
                    format!("ProtocolMismatch: daemon={daemon}, client={client}, pid={pid}")
                }
                other => format!(
                    "error kind {:?} (payload redacted)",
                    std::mem::discriminant(other)
                ),
            },
        };
        if previous.as_ref() != Some(&state) {
            previous = Some(state.clone());
            if observations.len() == 32 {
                observations.pop_front();
                dropped += 1;
            }
            observations.push_back((started.elapsed(), state));
        }
        if let Ok(entries) = listed {
            if let Some(shell) = entries
                .into_iter()
                .find(|entry| entry.session.starts_with("desktop-") && entry.exited.is_none())
            {
                break shell;
            }
        }
        if started.elapsed() >= within {
            // Only the app's startup-error marker leaves the test pane. Its
            // entire variable detail is redacted, including paths and secrets.
            let startup = app.try_run_async_with(
                "const done = arguments[arguments.length - 1];
                 const pane = document.querySelector('.xterm');
                 if (!pane) { done({ status: 'test pane absent' }); return; }
                 const rows = pane.querySelectorAll('[data-term-rows] > div');
                 const found = [...rows].some(row =>
                   (row.textContent ?? '').trimStart().startsWith('[hylla] failed to start shell:'));
                 done({ status: rows.length ? 'read visible rows only' : 'text rows unavailable',
                   startupError: found ? '[hylla] failed to start shell: [redacted]' : null });",
                serde_json::json!([]),
            ).await.unwrap_or_else(|_| serde_json::json!({"status": "WebDriver unavailable (detail redacted)"}));
            panic!("{what}: a desktop shell: not within {within:?}; daemon list state changes={observations:?}; dropped={dropped}; startup={startup}");
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    let daemon = hylla_sessions::identify(&socket, ASK).expect("the daemon");
    armed(&app).await;
    if let Some(before) = before {
        let ran = app.run_async(before).await;
        assert_eq!(ran["ok"], true, "{what}: {ran}");
    }
    let report = data.join("native-input.json");
    quits_unasked(&app, pid, what, input, &report)
        .await
        .unwrap_or_else(|why| panic!("{why}"));
    let mut reaped = app.end().await;
    // Gone: nothing may signal its pid again, which the system may reuse.
    reaped.pid = None;
    assert!(
        alive(daemon.pid),
        "{what}: the quit ended the terminal service"
    );
    assert!(alive(shell.pid), "{what}: the quit ended the shell");
    let held = hylla_sessions::list(&socket, ASK).expect("the listing");
    assert!(
        held.iter()
            .any(|l| l.session == shell.session && l.pid == shell.pid && l.exited.is_none()),
        "{what}: the shell is not held after the quit: {held:?}"
    );
    println!(
        "{what}: pid {pid} quit unasked; shell {} (pid {}) runs on in daemon pid {}",
        shell.session, shell.pid, daemon.pid
    );
    reaped.confirm_quit_app_exit(false).expect("quit app exit");
    fixture
        .finish_with(stop_daemon, || reaped.forget_quit_bundle())
        .expect("quit fixture cleanup");
    drop(reaped);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_the_menus_quit_ends_the_app_unasked() {
    quits_keeping_the_shells(
        "real_app_the_menus_quit_ends_the_app_unasked",
        serde_json::json!({ "kind": "quit_menu_item" }),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_the_docks_quit_ends_the_app_unasked() {
    quits_keeping_the_shells(
        "real_app_the_docks_quit_ends_the_app_unasked",
        serde_json::json!({ "kind": "quit_apple_event" }),
    )
    .await;
}

/// Shutting down, restarting or logging out of the Mac: the system's quit,
/// carrying its reason, ends Hylla at once, with no dialog and without
/// waiting for the page, since a quit the app holds calls the Mac's shutdown
/// off. The page here can never quit the app itself ([`PAGE_NEVER_QUITS`]),
/// so the app ends only if it held nothing. The quit is sent to this app
/// alone; the Mac is never shut down, so the terminal service is still there
/// to be checked, and whether the Mac's own shutdown then goes on is not
/// shown here.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_shutting_down_restarting_or_logging_out_ends_the_app_unheld() {
    for code in ["shut", "rest", "logo"] {
        quits_keeping_the_shells_with(
            &format!(
                "real_app_shutting_down_restarting_or_logging_out_ends_the_app_unheld ({code})"
            ),
            serde_json::json!({ "kind": "quit_apple_event", "reason": code }),
            Some(PAGE_NEVER_QUITS),
        )
        .await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_closing_the_window_ends_the_app_unasked() {
    quits_keeping_the_shells(
        "real_app_closing_the_window_ends_the_app_unasked",
        serde_json::json!({ "kind": "close_window" }),
    )
    .await;
}

/// Cmd-Q, sent as the key a person presses.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_cmd_q_ends_the_app_unasked() {
    quits_keeping_the_shells(
        "real_app_cmd_q_ends_the_app_unasked",
        serde_json::json!({ "kind": "command_key", "chars": "q", "key_code": 12 }),
    )
    .await;
}

/// A paused debounce makes the page-exit edge independent of WebDriver speed.
/// The real click, IPC, database and next boot are not replaced.
const CHOOSE_BEFORE_SAVE: &str = "const done = arguments[arguments.length - 1];
  const button = document.querySelector('[aria-label=\"Workspace panels\"] button[data-panel-id=\"terminals\"]');
  if (!button) { done({ ok: false, error: 'no Terminals button' }); return; }
  const timeout = window.setTimeout.bind(window);
  window.__heldLayoutTimers = 0;
  window.setTimeout = (callback, delay, ...args) => {
    if (delay === 300) {
      window.__heldLayoutTimers++;
      return timeout(callback, 2147483647, ...args);
    }
    return timeout(callback, delay, ...args);
  };
  button.click();
  timeout(() => done({ ok: button.getAttribute('aria-pressed') === 'true'
    && window.__heldLayoutTimers > 0, held: window.__heldLayoutTimers }), 0);";

async fn saved_layout(app: &RealApp) -> serde_json::Value {
    let answer = app
        .run_async(
            "const done = arguments[arguments.length - 1];
             window.__TAURI_INTERNALS__.invoke('hylla_ui_layout_get')
               .then((row) => done({ ok: true, row }),
                 (e) => done({ ok: false, error: String(e) }));",
        )
        .await;
    assert_eq!(answer["ok"], true, "{answer}");
    answer["row"].clone()
}

async fn files_baseline(app: &RealApp) {
    armed(app).await;
    // Files showing already, a press on it folds the sidebar, and the fold
    // then takes the rail away: a second press on the same button, landing
    // after that, reaches nothing. Switching to another panel and back never
    // folds, and each press finds its button afresh once the last one drew.
    let shown = app
        .run_async(&press_panel("explorer", "source-control"))
        .await;
    assert_eq!(shown["ok"], true, "{shown}");
    if shown["pressed"] == "source-control" {
        app.until_ok(
            "Source control shown before Files is chosen again",
            Duration::from_secs(30),
            &panel_pressed("source-control"),
        )
        .await;
        let back = app.run_async(&press_panel("explorer", "explorer")).await;
        assert_eq!(back["ok"], true, "{back}");
    }
    // Only the baseline waits for a save. The choice under test never does.
    app.until_ok(
        "Files saved before the choice under test",
        Duration::from_secs(30),
        "const done = arguments[arguments.length - 1];
         window.__TAURI_INTERNALS__.invoke('hylla_ui_layout_get')
           .then((row) => done({ ok: row?.active.primary === 'explorer', row }));",
    )
    .await;
}

/// Presses the Workspace rail's `view` button, or `instead` when `view` is
/// showing already, and says which it pressed.
fn press_panel(view: &str, instead: &str) -> String {
    format!(
        "const done = arguments[arguments.length - 1];
         const rail = (id) => document.querySelector('[aria-label=\"Workspace panels\"] button[data-panel-id=\"' + id + '\"]');
         const shown = rail('{view}')?.getAttribute('aria-pressed') === 'true';
         const id = shown ? '{instead}' : '{view}';
         const button = rail(id);
         if (!button) {{ done({{ ok: false, error: 'no ' + id + ' button' }}); return; }}
         button.click();
         done({{ ok: true, pressed: id }});"
    )
}

/// Answers `ok` once the Workspace rail shows `view` pressed.
fn panel_pressed(view: &str) -> String {
    format!(
        "const done = arguments[arguments.length - 1];
         done({{ ok: document.querySelector('[aria-label=\"Workspace panels\"] button[data-panel-id=\"{view}\"]')
           ?.getAttribute('aria-pressed') === 'true' }});"
    )
}

/// Relaunches only once the first launch's daemon has ended, so it leaves out
/// a relaunch onto a live daemon: that hand-over, as after an update, is
/// `real_app_update_keeps_shells`'s.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_quit_keeps_a_sidebar_choice_before_its_debounce() {
    let bin = real_app::wdio_bin("real_app_quit_keeps_a_sidebar_choice_before_its_debounce");
    let fixture = QuitFixture::new();
    let data = &fixture.data;
    let app = fixture
        .launch_with(|data, home| RealApp::launch_quit(&bin, data, home))
        .await;
    files_baseline(&app).await;
    let chose = app.run_async(CHOOSE_BEFORE_SAVE).await;
    assert_eq!(chose["ok"], true, "{chose}");
    assert_eq!(saved_layout(&app).await["active"]["primary"], "explorer");
    let pid = app.app.pid.expect("app pid");
    quits_unasked(
        &app,
        pid,
        "quit after a sidebar choice",
        serde_json::json!({ "kind": "quit_menu_item" }),
        &data.join("quit.json"),
    )
    .await
    .unwrap_or_else(|why| panic!("{why}"));
    let mut before = app.end().await;
    before.confirm_quit_app_exit(false).expect("first app exit");
    before.pid = None;
    fixture
        .between_launches(stop_daemon)
        .expect("first launch's daemon ended before the relaunch");
    let again = RealApp::relaunch(&bin, data, before).await;
    armed(&again).await;
    assert_eq!(
        saved_layout(&again).await["active"]["primary"],
        "terminals",
        "the quit discarded the last sidebar choice"
    );
    again.until_ok(
        "the relaunched sidebar shows Terminals",
        Duration::from_secs(30),
        "const done = arguments[arguments.length - 1];
         done({ ok: document.querySelector('[aria-label=\"Workspace panels\"] button[data-panel-id=\"terminals\"]')
           ?.getAttribute('aria-pressed') === 'true' });",
    )
    .await;
    let mut final_app = again.end().await;
    final_app
        .confirm_quit_app_exit(true)
        .expect("relaunched app exit");
    fixture
        .finish_with(stop_daemon, || final_app.forget_quit_bundle())
        .expect("relaunched quit fixture cleanup");
    drop(final_app);
}

/// Opens a terminal the way a person does: the Terminals panel's "New
/// terminal".
async fn open_terminal(app: &RealApp) {
    app.until_ok(
        "a terminal",
        Duration::from_secs(60),
        "const done = arguments[arguments.length - 1];
         if (document.querySelector('.xterm')) { done({ ok: true }); return; }
         const make = document.querySelector('button[aria-label=\"New terminal\"]');
         const panel = [...document.querySelectorAll('[data-panel-id]')]
           .find((b) => /terminal/i.test(b.dataset.panelId));
         if (make) make.click();
         else if (panel && panel.getAttribute('aria-pressed') !== 'true') panel.click();
         else document.querySelector('aside[data-folded=\"true\"] > button')?.click();
         done({ ok: false });",
    )
    .await;
}
