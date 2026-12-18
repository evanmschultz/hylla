//! Updating the app keeps every shell: the real app, its real session daemon
//! and a real shell. The app opens a terminal, an install asks it to "update
//! now", it quits without asking, its executables are replaced by new files,
//! and the relaunched app finds the same shell, still running, now held by a
//! daemon running the new install's own daemon program.
//!
//! The same check run with the daemon killed between the quit and the
//! relaunch must fail: a check that passes either way proves nothing.
//!
//! Opt-in, as every real-app suite is: it opens a window, and it needs a
//! binary that embeds the front end, which opens the first terminal.
//! `#[ignore]`d, so a default run reports it SKIPPED; asked for with
//! `--run-ignored` and no binary, it fails as NOT RUN.

#![cfg(target_os = "macos")]

use crate::real_app;

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hylla_sessions::{identify, list, Listed};
use real_app::{background, RealApp};

/// A binary built with `--features wdio,tauri/custom-protocol`, as the
/// real-app tier builds it.
const BIN_ENV: &str = "HYLLA_REALAPP_BIN";
const ASK: Duration = Duration::from_secs(2);

fn bin(test: &str) -> PathBuf {
    std::env::var_os(BIN_ENV)
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            panic!("NOT RUN {test}: set {BIN_ENV} to a binary built with --features wdio")
        })
}

/// A short folder of the test's own: the data directory's sockets must fit
/// a unix socket path.
fn short_dir(prefix: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(prefix)
        .tempdir()
        .expect("tempdir")
}

fn env(data: &Path, home: &Path) -> Vec<(&'static str, String)> {
    vec![
        ("HYLLA_DATA_DIR", data.display().to_string()),
        ("HOME", home.display().to_string()),
        // Its WebDriver on a port of its own, unused here, never a shared one.
        ("TAURI_WEBDRIVER_PORT", background::free_port().to_string()),
    ]
}

fn alive(pid: u32) -> bool {
    // SAFETY: signal 0 only asks whether the pid exists.
    unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
}

/// Re-checks `probe` until it gives an answer or `within` passes.
fn until<T>(what: &str, within: Duration, mut probe: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + within;
    loop {
        if let Some(found) = probe() {
            return found;
        }
        assert!(Instant::now() < deadline, "{what}: not within {within:?}");
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// The desktop terminal the app opened at launch, at its prompt; on none,
/// panics with what the app and its daemon wrote.
fn desktop_shell(socket: &Path, app: &background::Reaped) -> Listed {
    let deadline = Instant::now() + Duration::from_secs(90);
    loop {
        let found = list(socket, ASK).ok().and_then(|listed| {
            listed
                .into_iter()
                .find(|l| l.session.starts_with("desktop-") && l.exited.is_none())
        });
        if let Some(found) = found {
            return found;
        }
        if Instant::now() >= deadline {
            let log = socket.with_file_name("sessions-daemon.log");
            panic!(
                "the app opened no terminal within 90s. The app wrote:\n{}\nIts daemon's log \
                 {}:\n{}",
                app.output(),
                log.display(),
                std::fs::read_to_string(&log).unwrap_or_else(|e| format!("<{e}>"))
            );
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// What an install sends: the one request that quits the app from outside.
fn update_now(data: &Path) -> serde_json::Value {
    let token = std::fs::read_to_string(data.join("app-control.token")).expect("the token");
    let mut stream = UnixStream::connect(data.join("app-control.sock")).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .expect("bound the read");
    let request = serde_json::json!({
        "action": "update_now",
        "token": token,
        "requester": "update_keeps_shells test",
        "notice_ms": 3000,
    });
    writeln!(stream, "{request}").expect("send");
    let mut line = String::new();
    BufReader::new(stream)
        .read_line(&mut line)
        .expect("the answer");
    serde_json::from_str(&line).unwrap_or_else(|e| panic!("{line:?}: {e}"))
}

/// The process listing's name for `pid`.
fn listed_name(pid: u32) -> String {
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: `buf` is a live buffer of the length passed.
    let n = unsafe { libc::proc_pidpath(pid as i32, buf.as_mut_ptr().cast(), buf.len() as u32) };
    assert!(n > 0, "pid {pid} has no program");
    String::from_utf8_lossy(&buf[..n as usize]).into_owned()
}

/// The kernel's short name for `pid`, as `ps -o comm` and Activity Monitor
/// list it.
fn comm(pid: u32) -> String {
    let mut buf = [0u8; 64];
    // SAFETY: `buf` is a live buffer of the length passed.
    let n = unsafe { libc::proc_name(pid as i32, buf.as_mut_ptr().cast(), buf.len() as u32) };
    assert!(n > 0, "pid {pid} has no name");
    String::from_utf8_lossy(&buf[..n as usize]).into_owned()
}

/// The pid of the daemon `app` says it started, from its own log line.
fn started_daemon(app: &background::Reaped) -> u32 {
    const SAID: &str = "terminal sessions: started daemon pid ";
    until(
        "the app to say which daemon it started",
        Duration::from_secs(30),
        || {
            let out = app.output();
            let at = out.find(SAID)? + SAID.len();
            out[at..]
                .split(|c: char| !c.is_ascii_digit())
                .next()?
                .parse()
                .ok()
        },
    )
}

/// The daemon a fresh data directory's first launch starts runs as its own
/// program from the start: the one serving is the very one the app started,
/// so no handover hid a daemon started as the app, and the kernel names it
/// `hylla-sessions`.
fn first_start_is_its_own_program(app: &background::Reaped, serving: u32) {
    let started = started_daemon(app);
    assert_eq!(
        serving,
        started,
        "the app started daemon pid {started}, but pid {serving} serves: a handover replaced the \
         first daemon. The app wrote:\n{}",
        app.output()
    );
    let out = app.output();
    assert!(
        !out.contains("moved every terminal"),
        "a fresh launch moved its terminals:\n{out}"
    );
    assert_eq!(
        comm(started),
        background::DAEMON_PROGRAM,
        "the first daemon is not its own program"
    );
}

/// Every live desktop shell the old daemon holds once the app has quit: the
/// whole set the first app opened, since a quit app opens no more. `first`
/// must be among them, and each must still run.
fn opened_shells(socket: &Path, first: &Listed) -> Vec<Listed> {
    let listed = list(socket, ASK).expect("the old daemon's listing after the quit");
    let opened: Vec<Listed> = listed
        .iter()
        .filter(|l| l.session.starts_with("desktop-") && l.exited.is_none())
        .cloned()
        .collect();
    assert!(
        opened
            .iter()
            .any(|l| l.session == first.session && l.pid == first.pid),
        "the quit ended the shell {} (pid {}); the daemon holds {listed:#?}",
        first.session,
        first.pid
    );
    for shell in &opened {
        assert!(
            alive(shell.pid),
            "the quit ended the shell {} (pid {}); the daemon holds {listed:#?}",
            shell.session,
            shell.pid
        );
    }
    opened
}

/// What the apps and daemons left, read before any drop removes it: the
/// daemon that answered, whether the old one still runs, the full listing,
/// the per-test daemon log and both apps' own output.
struct Witness<'a> {
    socket: &'a Path,
    old_daemon: u32,
    first_said: &'a str,
    second: &'a background::Reaped,
}

impl Witness<'_> {
    fn report(
        &self,
        answered: Option<&hylla_sessions::Identity>,
        listed: Result<&[Listed], String>,
    ) -> String {
        let log = self.socket.with_file_name("sessions-daemon.log");
        let answered = match answered {
            Some(i) => format!("pid {} running {} ({i:?})", i.pid, path_of(i.pid)),
            None => "<no daemon of the new install answered>".to_owned(),
        };
        let listed = match listed {
            Ok(listed) => format!("{listed:#?}"),
            Err(e) => format!("<no listing: {e}>"),
        };
        format!(
            "The answering daemon: {answered}.\nThe old daemon (pid {}) alive: {}.\nThe daemon \
             holds:\n{listed}\nIts log {}:\n{}\nThe first app wrote:\n{}\nThe relaunched app \
             wrote:\n{}",
            self.old_daemon,
            alive(self.old_daemon),
            log.display(),
            std::fs::read_to_string(&log).unwrap_or_else(|e| format!("<{e}>")),
            self.first_said,
            self.second.output()
        )
    }
}

/// [`listed_name`] for a report: a pid that has ended says so instead.
fn path_of(pid: u32) -> String {
    if alive(pid) {
        listed_name(pid)
    } else {
        format!("<pid {pid} has ended>")
    }
}

/// Whether every shell in `before` lived through the update: the relaunched
/// app's daemon runs the new daemon program and holds each very shell,
/// running. On any shell that did not, the verdict carries each shell's own
/// verdict and all `witness` saw.
fn shells_moved(
    socket: &Path,
    program: &Path,
    before: &[Listed],
    witness: &Witness,
) -> Result<String, Failed> {
    let ino = std::fs::metadata(program).expect("the new program").ino();
    let within = Duration::from_secs(90);
    let deadline = Instant::now() + within;
    let identity = loop {
        if let Some(found) = identify(socket, ASK)
            .ok()
            .filter(|i| i.exe_ino == Some(ino))
        {
            break found;
        }
        if Instant::now() >= deadline {
            let now = list(socket, ASK);
            panic!(
                "a daemon of the new install: not within {within:?}.\n{}",
                witness.report(None, now.as_deref().map_err(|e| e.to_string()))
            );
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    let listed = match list(socket, ASK) {
        Ok(listed) => listed,
        Err(e) => {
            let e = e.to_string();
            return Err(Failed {
                verdict: format!("no listing: {e}"),
                evidence: witness.report(Some(&identity), Err(e)),
            });
        }
    };
    let mut verdicts = Vec::with_capacity(before.len());
    let mut all_kept = true;
    for shell in before {
        let kept = listed
            .iter()
            .find(|l| l.session == shell.session && l.pid == shell.pid);
        let verdict = match kept {
            Some(l) if l.exited.is_none() && alive(shell.pid) => format!(
                "shell {} (pid {}) held by daemon pid {} running {}",
                l.session,
                l.pid,
                identity.pid,
                listed_name(identity.pid)
            ),
            Some(l) => {
                all_kept = false;
                format!(
                    "the shell {} (pid {}) ended in the update: {:?}; its pid alive: {}",
                    l.session,
                    l.pid,
                    l.exited,
                    alive(shell.pid)
                )
            }
            None => {
                all_kept = false;
                format!(
                    "the shell {} (pid {}) is gone after the update; its pid alive: {}",
                    shell.session,
                    shell.pid,
                    alive(shell.pid)
                )
            }
        };
        verdicts.push(verdict);
    }
    let verdicts = verdicts.join("\n");
    if all_kept {
        Ok(verdicts)
    } else {
        Err(Failed {
            verdict: verdicts,
            evidence: witness.report(Some(&identity), Ok(&listed)),
        })
    }
}

/// A check that found a shell lost: each shell's verdict, and the evidence
/// kept apart, so a run that expects the loss can say only the verdict.
struct Failed {
    verdict: String,
    evidence: String,
}

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}\n{}", self.verdict, self.evidence)
    }
}

/// Opens a terminal the way a person does: a fresh data dir opens none, and
/// the Terminals panel's "New terminal" makes one.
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

/// Holding only the layout debounce keeps the exit edge independent of driver speed.
async fn pending_sidebar_choice(app: &RealApp) {
    app.until_ok(
        "the quit guard to be armed",
        Duration::from_secs(30),
        "const done = arguments[arguments.length - 1];
         done({ ok: document.documentElement.dataset.quitGuard === 'armed' });",
    )
    .await;
    let baseline = app
        .run_async(
            "const done = arguments[arguments.length - 1];
             const button = document.querySelector('[aria-label=\"Workspace panels\"] button[data-panel-id=\"explorer\"]');
             if (!button) { done({ ok: false }); return; }
             if (button.getAttribute('aria-pressed') === 'true') {
               button.click();
               setTimeout(() => { button.click(); done({ ok: true }); }, 0);
             } else {
               button.click(); done({ ok: true });
             }",
        )
        .await;
    assert_eq!(baseline["ok"], true, "{baseline}");
    app.until_ok(
        "Files saved before the update choice",
        Duration::from_secs(30),
        "const done = arguments[arguments.length - 1];
         window.__TAURI_INTERNALS__.invoke('hylla_ui_layout_get')
           .then((row) => done({ ok: row?.active.primary === 'explorer', row }),
             (e) => done({ ok: false, error: String(e) }));",
    )
    .await;
    let chose = app
        .run_async(
            "const done = arguments[arguments.length - 1];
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
               && window.__heldLayoutTimers > 0, held: window.__heldLayoutTimers }), 0);",
        )
        .await;
    assert_eq!(chose["ok"], true, "{chose}");
    assert_eq!(saved_layout(app).await["active"]["primary"], "explorer");
}

/// One update, start to finish; `kill_daemon` ends the daemon between the quit
/// and the relaunch. Returns the check's verdict.
async fn update(bin: &Path, kill_daemon: bool) -> Result<String, Failed> {
    let data = short_dir("uk");
    let home = short_dir("ukh");
    let socket = data.path().join(hylla_config::TERMINAL_SESSIONS_SOCKET);

    let app = RealApp::launch_in_home(&bin.display().to_string(), data.path(), home.path()).await;
    open_terminal(&app).await;
    if !kill_daemon {
        pending_sidebar_choice(&app).await;
    }
    let mut first = app.end().await;
    let env = env(data.path(), first.home());
    let app_pid = first.pid.expect("the app's pid");
    let before = desktop_shell(&socket, &first);
    let old = identify(&socket, ASK).expect("the daemon");
    first_start_is_its_own_program(&first, old.pid);
    let program = PathBuf::from(old.exe.clone().expect("the daemon's program"));
    assert!(
        program.ends_with(Path::new("Contents/MacOS").join(background::DAEMON_PROGRAM)),
        "the daemon runs {program:?}, not its own program"
    );
    let name = listed_name(old.pid);
    assert!(
        name.ends_with(&format!("/{}", background::DAEMON_PROGRAM)),
        "the daemon is listed as {name:?}"
    );

    let answer = update_now(data.path());
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(answer["pid"], app_pid, "{answer}");
    println!("update now answered {answer}");
    until("the app to quit", Duration::from_secs(30), || {
        (!alive(app_pid)).then_some(())
    });
    // Gone: nothing may signal its pid again, which the system may reuse.
    first.pid = None;
    // Read now: the relaunch, under the same id, removes the first app's log.
    let first_said = first.output();
    assert!(alive(old.pid), "the quit ended the session daemon");
    let opened = opened_shells(&socket, &before);
    let audit = std::fs::read_to_string(data.path().join("app-control-audit.jsonl"))
        .expect("the update was recorded");
    assert!(
        audit.contains("\"outcome\":\"quitting\"")
            && audit.contains("\"requester\":\"update_keeps_shells test\""),
        "{audit}"
    );

    if kill_daemon {
        // SAFETY: kill(2) on the daemon this test's own app started.
        unsafe { libc::kill(old.pid as libc::pid_t, libc::SIGKILL) };
        until("the daemon to die", Duration::from_secs(10), || {
            (!alive(old.pid)).then_some(())
        });
    }

    // The update: the wrapper is made again, so both executables are new
    // files at the old paths, as an install leaves them. The quit app's hold
    // on its id goes first, or the relaunch would wait on this test itself.
    if !kill_daemon {
        let second = RealApp::relaunch(&bin.display().to_string(), data.path(), first).await;
        let witness = Witness {
            socket: &socket,
            old_daemon: old.pid,
            first_said: &first_said,
            second: &second.app,
        };
        let verdict = shells_moved(&socket, &program, &opened, &witness);
        second
            .until_ok(
                "the relaunched quit guard to be armed",
                Duration::from_secs(30),
                "const done = arguments[arguments.length - 1];
                 done({ ok: document.documentElement.dataset.quitGuard === 'armed' });",
            )
            .await;
        assert_eq!(
            saved_layout(&second).await["active"]["primary"],
            "terminals",
            "The installer update discarded the pending sidebar choice"
        );
        second
            .until_ok(
                "the relaunched sidebar shows Terminals",
                Duration::from_secs(30),
                "const done = arguments[arguments.length - 1];
                 done({ ok: document.querySelector('[aria-label=\"Workspace panels\"] button[data-panel-id=\"terminals\"]')
                   ?.getAttribute('aria-pressed') === 'true' });",
            )
            .await;
        drop(second.end().await);
        return verdict;
    }
    // The claim passes straight to the relaunch: a run of this test in another
    // lane must never take the id in between, replace the shared wrapper and,
    // at its end, reap what runs from it.
    let held = first.hand_over();
    let second = background::launch_held(bin, &env, None, held, background::FirstLook::AtOnce);
    let witness = Witness {
        socket: &socket,
        old_daemon: old.pid,
        first_said: &first_said,
        second: &second,
    };
    let verdict = shells_moved(&socket, &program, &opened, &witness);
    drop(second);
    verdict
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_update_listener_uses_only_its_explicit_data_root() {
    use hylla_app_lib::update_now::{SOCKET_FILE, TOKEN_FILE};
    use std::os::unix::fs::{FileTypeExt, PermissionsExt};

    let bin = bin("real_app_update_listener_uses_only_its_explicit_data_root");
    let root = PathBuf::from(crate::real_app::fixture_root());
    assert!(root.is_absolute(), "the owned root must be absolute");
    let data = tempfile::Builder::new()
        .prefix("a")
        .tempdir_in(&root)
        .expect("root A");
    let wrong = tempfile::Builder::new()
        .prefix("b")
        .tempdir_in(&root)
        .expect("root B");
    let app = RealApp::launch(&bin.display().to_string(), data.path()).await;
    let endpoint = data.path().join(SOCKET_FILE);
    let metadata = std::fs::symlink_metadata(&endpoint).unwrap_or_else(|e| {
        panic!(
            "startup did not publish a listener under explicit root A: {e}\n{}",
            app.app.output()
        )
    });
    assert!(metadata.file_type().is_socket());
    assert_eq!(metadata.permissions().mode() & 0o777, 0o600);
    assert_eq!(
        std::fs::metadata(data.path().join(TOKEN_FILE))
            .expect("launch credential")
            .permissions()
            .mode()
            & 0o777,
        0o600
    );

    // B must fail before A is contacted; neither a credential nor a fallback is supplied.
    let before = std::fs::read_dir(wrong.path()).expect("B").count();
    let error =
        UnixStream::connect(wrong.path().join(SOCKET_FILE)).expect_err("B reached a listener");
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    assert_eq!(std::fs::read_dir(wrong.path()).expect("B").count(), before);
    assert!(!wrong.path().join(TOKEN_FILE).exists());

    // A real reply after the B failure distinguishes isolation from an absent listener.
    let mut stream = UnixStream::connect(&endpoint).expect("A listener");
    stream.set_read_timeout(Some(ASK)).expect("bounded read");
    stream.set_write_timeout(Some(ASK)).expect("bounded write");
    writeln!(stream, "{{}}").expect("send invalid request");
    let mut line = String::new();
    BufReader::new(stream)
        .read_line(&mut line)
        .expect("A reply");
    let answer: serde_json::Value = serde_json::from_str(&line).expect("JSON refusal");
    assert_eq!(answer["ok"], false, "{answer}");
    assert!(
        answer["error"].as_str().is_some_and(|why| !why.is_empty()),
        "{answer}"
    );
    let mut owned = app.end().await;
    assert!(owned.alive(), "a refused request ended the app");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_update_listener_collision_preserves_the_file_and_reports_why() {
    use hylla_app_lib::update_now::SOCKET_FILE;

    let bin = bin("real_app_update_listener_collision_preserves_the_file_and_reports_why");
    let root = PathBuf::from(crate::real_app::fixture_root());
    assert!(root.is_absolute(), "the owned root must be absolute");
    let data = tempfile::Builder::new()
        .prefix("c")
        .tempdir_in(root)
        .expect("owned collision root");
    let endpoint = data.path().join(SOCKET_FILE);
    std::fs::write(&endpoint, b"owned collision sentinel").expect("collision fixture");
    let app = RealApp::launch(&bin.display().to_string(), data.path()).await;
    let output = app.app.output();
    assert!(
        output.contains("nothing can ask this app to update") && output.contains("is not a socket"),
        "{output}"
    );
    assert_eq!(
        std::fs::read(&endpoint).expect("preserved fixture"),
        b"owned collision sentinel"
    );
    assert!(
        UnixStream::connect(&endpoint).is_err(),
        "a regular file became a listener"
    );
    let mut owned = app.end().await;
    assert!(owned.alive(), "a listener failure ended the app");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_an_update_quits_without_asking_and_every_shell_lives_on() {
    let bin = bin("real_app_an_update_quits_without_asking_and_every_shell_lives_on");
    let moved = update(&bin, false)
        .await
        .unwrap_or_else(|why| panic!("{why}"));
    println!("{moved}");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_the_update_check_fails_when_the_daemon_is_killed_in_between() {
    let bin = bin("real_app_the_update_check_fails_when_the_daemon_is_killed_in_between");
    match update(&bin, true).await {
        Err(why) => println!("refused as it must be: {}", why.verdict),
        Ok(moved) => panic!("the check passed with the daemon killed: {moved}"),
    }
}

/// What the person sees as an update quits the app, in the real window: the
/// notice covers it, names who asked, says the terminals keep
/// running, and is announced to a screen reader. Raised from the page, so the app stays up to
/// be looked at; with `HYLLA_REALAPP_SHOT_DIR` set, its pixels are kept there.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_the_update_notice_says_what_happens_and_is_announced() {
    let bin = bin("real_app_the_update_notice_says_what_happens_and_is_announced");
    let data = short_dir("un");
    let app = RealApp::launch(&bin.display().to_string(), data.path()).await;
    // Raised again on every look until the notice shows: the page loads
    // before React mounts the notice and it starts to listen, and an event
    // sent before then reaches no one. The notice takes only the first it
    // hears. The app's own path does not need the first event heard: an
    // update asked for before the page listens goes on with no notice, as no
    // page holds a file yet (`settle` in `src/update_now.rs`).
    let seen = app
        .until_ok(
            "the update notice",
            Duration::from_secs(20),
            "const done = arguments[arguments.length - 1];
             const notice = document.querySelector('[data-testid=\"updating-notice\"]');
             const status = notice?.querySelector('[role=\"status\"]');
             if (!status) {
               window.__TAURI_INTERNALS__.invoke('plugin:event|emit',
                 { event: 'hylla:updating', payload: 'update notice test' })
                 .then(() => done({ ok: false }), (e) => done({ ok: false, error: String(e) }));
               return;
             }
             const box = notice.getBoundingClientRect();
             done({ ok: true, text: status.textContent, live: status.getAttribute('aria-live'),
                    covers: box.width >= innerWidth && box.height >= innerHeight });",
        )
        .await;
    if let Some(dir) = std::env::var_os(real_app::SHOT_DIR_ENV) {
        app.screenshot(&PathBuf::from(dir).join("real-app-update-notice.png"))
            .await;
    }
    drop(app.end().await);
    assert_eq!(
        seen["text"],
        "Updating Hylla…Asked by update notice test.Your terminals keep running.Hylla opens \
         again when the update is in.",
        "{seen}"
    );
    assert_eq!(seen["live"], "assertive", "{seen}");
    assert_eq!(seen["covers"], true, "{seen}");
}

/// An update never drops unsaved work, in the real window, asked for on the
/// app's real socket as an install asks. `app/tests/real-app/update-waits.test.ts`
/// runs on an app of its own, which it ends: a request is held while a draft
/// could not be kept and refused on "Not now"; with a file unsaved the update
/// asks nothing, keeps a recovery copy and quits the app. The app then starts
/// again on the same data dir, home and bundle id, and
/// `app/tests/real-app/update-waits-after.test.ts` finds the copy in the
/// store and the file open with it as unsaved changes, the file on disk as it
/// was.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_an_update_keeps_an_unsaved_file_and_reopens_it_unsaved() {
    let test = "real_app_an_update_keeps_an_unsaved_file_and_reopens_it_unsaved";
    let bin = real_app::wdio_bin(test);
    let data = tempfile::tempdir().expect("data dir");
    // One home for both launches, kept past the first: the relaunch restores
    // the first launch's tabs, and the unsaved file is in this home.
    let home_dir = tempfile::tempdir_in(crate::real_app::fixture_root()).expect("app's home");
    let home = std::fs::canonicalize(home_dir.path()).expect("resolved home");
    let made = data.path().join("update-waits.json");
    let env = [
        ("HYLLA_REALAPP_DATA_DIR", data.path()),
        ("HYLLA_REALAPP_UPDATE_WAITS_FILE", made.as_path()),
    ];

    let first = RealApp::launch_in_home(&bin, data.path(), &home).await;
    let base = first.base().to_owned();
    let mut first = first.end().await;
    let before = real_app::Specs {
        test,
        specs: &["tests/real-app/update-waits.test.ts"],
        bin: &bin,
        data: data.path(),
        env: &env,
        writer: real_app::Writer::None,
    }
    .run(&base, &home)
    .await;
    // The spec's update quits the app through its own exit.
    let deadline = Instant::now() + Duration::from_secs(30);
    while first.alive() {
        if Instant::now() > deadline {
            first.stop();
            panic!("{test}: the update was to end the app, and it still ran");
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    before.check();
    assert!(
        made.exists(),
        "{test}: the first spec wrote nothing to {}",
        made.display()
    );

    let second = RealApp::relaunch(&bin, data.path(), first).await;
    let base = second.base().to_owned();
    let mut second = second.end().await;
    let after = real_app::Specs {
        test,
        specs: &["tests/real-app/update-waits-after.test.ts"],
        bin: &bin,
        data: data.path(),
        env: &env,
        writer: real_app::Writer::None,
    }
    .run(&base, &home)
    .await;
    let gone = (!second.alive()).then(|| second.exit_report());
    second.stop();
    if let Some(gone) = gone {
        panic!("while the specs ran, {gone}");
    }
    after.check();
}

/// The daemon `child` serving `socket`, once it does; on none within 20s,
/// panics with whether it still runs, what the system lists it as, and what it
/// wrote to `said`.
fn old_daemon(
    socket: &Path,
    child: &mut std::process::Child,
    said: &Path,
) -> hylla_sessions::Identity {
    let within = Duration::from_secs(20);
    let deadline = Instant::now() + within;
    loop {
        if let Ok(found) = identify(socket, ASK) {
            return found;
        }
        if Instant::now() >= deadline {
            let status = child.try_wait();
            let ps = std::process::Command::new("ps")
                .args(["-o", "pid=,stat=,time=,etime=,comm=", "-p"])
                .arg(child.id().to_string())
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                .unwrap_or_else(|e| format!("<ps: {e}>"));
            panic!(
                "the old daemon: not within {within:?}. Ended: {status:?}. ps (pid, state, \
                 cpu time, elapsed, program):\n{ps}It wrote:\n{}",
                std::fs::read_to_string(said).unwrap_or_else(|e| format!("<{e}>"))
            );
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// The first update to a build with the daemon's own program: the daemon an
/// older build ran as the app itself (its executable behind `sessions-daemon`)
/// holds a shell, the app's executable becomes a new file, and the relaunched
/// app moves that shell, alive, to a daemon listed as `hylla-sessions`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_a_daemon_an_older_build_ran_as_the_app_moves_to_its_own_program() {
    let bin = bin("real_app_a_daemon_an_older_build_ran_as_the_app_moves_to_its_own_program");
    let data = short_dir("ul");
    let socket = data.path().join(hylla_config::TERMINAL_SESSIONS_SOCKET);
    let id = background::next_launch_id();
    let wrapper = background::wrap(&bin, &id);
    let app_exe = wrapper.join("Contents/MacOS/hylla-app");

    /// Ended with the test if it is still running then.
    struct Old(std::process::Child);
    impl Drop for Old {
        fn drop(&mut self) {
            if matches!(self.0.try_wait(), Ok(None)) {
                // Best effort: a kill or wait that fails leaves nothing more to do.
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
    }
    // The wrapper's executable is a new file, which macOS checks before its
    // first run, one file at a time: under a whole tier that wait is many
    // launches long, and it is not the daemon starting. Paid here, under the
    // bound every launch has, so the wait below times the daemon alone.
    background::admit(&app_exe, &[hylla_sessions::serve::APP_ARG, "--help"]);
    // As an older build started it; this build's app never does. What it says
    // goes to a file of its own, so a daemon that never serves says why.
    let said = data.path().join("old-daemon.log");
    let said_to = std::fs::File::create(&said).expect("the old daemon's log");
    let spawned = Instant::now();
    let mut old = Old(std::process::Command::new(&app_exe)
        .arg(hylla_sessions::serve::APP_ARG)
        .args(["serve", "--socket"])
        .arg(&socket)
        .args([
            "--client-write-timeout-ms",
            "5000",
            "--open-timeout-ms",
            "5000",
            "--input-timeout-ms",
            "5000",
        ])
        .stdin(std::process::Stdio::null())
        .stderr(said_to)
        .spawn()
        .expect("start a daemon as the app"));
    let before = old_daemon(&socket, &mut old.0, &said);
    println!("the old daemon served after {:?}", spawned.elapsed());
    assert!(
        listed_name(before.pid).ends_with("/hylla-app"),
        "the old daemon is listed as {:?}",
        listed_name(before.pid)
    );
    let open = hylla_sessions::Open {
        session: "older-build-shell".into(),
        argv: vec!["/bin/sh".into()],
        cwd: None,
        env: vec![("TERM".into(), "dumb".into())],
        cols: 80,
        rows: 24,
        ring_bytes: 64 * 1024,
        space: None,
        name: None,
        name_max_chars: None,
        requested_space: None,
    };
    let shell = hylla_sessions::Client::open(&socket, &open, ASK)
        .expect("a shell in the old daemon")
        .attached()
        .pid;

    // The update: the wrapper is made again, so the app's executable is a new
    // file at the old path, and the daemon's own program sits beside it.
    let app = RealApp::launch_as(&bin.display().to_string(), data.path(), &id).await;
    // A terminal makes the app reach its daemon, and moving it comes first.
    open_terminal(&app).await;
    let reaped = app.end().await;
    let now = until(
        "a daemon running its own program",
        Duration::from_secs(60),
        || identify(&socket, ASK).ok().filter(|i| i.pid != before.pid),
    );
    let name = listed_name(now.pid);
    let held = list(&socket, ASK).expect("the listing");
    let status = until("the old daemon to leave", Duration::from_secs(20), || {
        old.0.try_wait().expect("try_wait")
    });
    // Read before the cleanup, which ends the daemon and every shell in it.
    let shell_alive = alive(shell);
    drop(reaped);
    assert!(
        name.ends_with(&format!("/{}", background::DAEMON_PROGRAM)),
        "the moved daemon is listed as {name:?}"
    );
    assert!(
        held.iter()
            .any(|l| l.session == "older-build-shell" && l.pid == shell && l.exited.is_none()),
        "the older build's shell (pid {shell}) did not move: {held:?}"
    );
    assert!(shell_alive, "the shell died in the move");
    assert_eq!(
        status.code(),
        Some(0),
        "the old daemon did not leave by itself"
    );
    println!(
        "shell pid {shell} moved from pid {} ({}) to pid {} ({name})",
        before.pid,
        app_exe.display(),
        now.pid
    );
}
