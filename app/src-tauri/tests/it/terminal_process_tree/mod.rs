//! Owned kernel watches distinguish a dead process from a detached terminal.

use crate::real_app::{self, RealApp};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(30);
const ASK: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Identity {
    pid: i32,
    started: (u64, u64),
    sid: i32,
}

fn identity(pid: i32) -> Option<(Identity, u32)> {
    // SAFETY: this C structure contains integers and byte arrays only.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of_val(&info) as i32;
    // SAFETY: the writable structure has exactly the supplied size.
    let got =
        unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
    if got != size {
        return None;
    }
    // SAFETY: getsid reads only the specified process's session.
    let sid = unsafe { libc::getsid(pid) };
    (sid > 0).then_some((
        Identity {
            pid,
            started: (info.pbi_start_tvsec, info.pbi_start_tvusec),
            sid,
        },
        info.pbi_ppid,
    ))
}

struct Watched {
    identity: Identity,
    queue: OwnedFd,
    exited: bool,
}

impl Watched {
    fn new(pid: i32) -> Self {
        let before = identity(pid).expect("owned process exists before watch").0;
        // SAFETY: kqueue has no pointer arguments and returns a new descriptor.
        let fd = unsafe { libc::kqueue() };
        assert!(fd >= 0, "kqueue: {}", std::io::Error::last_os_error());
        // SAFETY: fd is a newly owned descriptor.
        let queue = unsafe { OwnedFd::from_raw_fd(fd) };
        let event = libc::kevent {
            ident: pid as libc::uintptr_t,
            filter: libc::EVFILT_PROC,
            flags: libc::EV_ADD | libc::EV_ENABLE | libc::EV_ONESHOT,
            fflags: libc::NOTE_EXIT,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        // SAFETY: one live change, no output buffer, no wait.
        let rc = unsafe { libc::kevent(fd, &event, 1, std::ptr::null_mut(), 0, std::ptr::null()) };
        assert_eq!(
            rc,
            0,
            "watch pid {pid}: {}",
            std::io::Error::last_os_error()
        );
        assert_eq!(
            identity(pid).map(|i| i.0),
            Some(before),
            "pid changed during registration"
        );
        Self {
            identity: before,
            queue,
            exited: false,
        }
    }

    fn poll(&mut self) -> bool {
        if self.exited {
            return true;
        }
        // SAFETY: kevent's result is an integer/pointer C structure.
        let mut event: libc::kevent = unsafe { std::mem::zeroed() };
        let timeout = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: one live result slot and a zero timeout, no changes.
        let n = unsafe {
            libc::kevent(
                self.queue.as_raw_fd(),
                std::ptr::null(),
                0,
                &mut event,
                1,
                &timeout,
            )
        };
        if n < 0 {
            let error = std::io::Error::last_os_error();
            assert_eq!(
                error.kind(),
                std::io::ErrorKind::Interrupted,
                "kevent: {error}"
            );
            return false;
        }
        if n == 1 {
            let ident = event.ident;
            let data = event.data;
            assert_eq!(ident, self.identity.pid as libc::uintptr_t);
            assert_eq!(event.filter, libc::EVFILT_PROC);
            assert_eq!(event.flags & libc::EV_ERROR, 0, "kevent error: {}", data);
            assert_ne!(event.fflags & libc::NOTE_EXIT, 0);
            self.exited = true;
        }
        self.exited
    }

    fn preserved(&mut self) {
        assert!(!self.poll(), "process exited: {:?}", self.identity);
        assert_eq!(
            identity(self.identity.pid).map(|i| i.0),
            Some(self.identity)
        );
    }

    /// Whether this exact process still runs, and what it is now: a kernel
    /// exit seen, or the pid's current identity and parent.
    fn report(&mut self) -> (bool, String) {
        let exited = self.poll();
        let now = identity(self.identity.pid);
        let same = now.map(|i| i.0) == Some(self.identity);
        let alive = !exited && same;
        // SAFETY: getpgid reads only the group of a pid.
        let group = unsafe { libc::getpgid(self.identity.pid) };
        (
            alive,
            format!(
                "{} {:?} kernel_exit={exited} now={:?} ppid={:?} pgid={group}",
                if alive { "ALIVE" } else { "DEAD" },
                self.identity,
                now.map(|i| i.0),
                now.map(|i| i.1),
            ),
        )
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        // The start time and session prevent cleanup from signalling a reused pid.
        if !self.exited && identity(self.identity.pid).map(|i| i.0) == Some(self.identity) {
            // SAFETY: this exact process was registered from the nonce fixture.
            let rc = unsafe { libc::kill(self.identity.pid, libc::SIGKILL) };
            if rc != 0 {
                eprintln!(
                    "owned cleanup pid {}: {}",
                    self.identity.pid,
                    std::io::Error::last_os_error()
                );
            }
        }
    }
}

struct Tree {
    processes: Vec<Watched>,
}

impl Tree {
    /// Every process of the tree still runs. A failure names the step and
    /// reports all three, and what the daemon says of the shell's session,
    /// so a hang-up (shell gone, its job alive) reads apart from a kill.
    fn preserved(&mut self, step: &str, socket: &Path) {
        const ROLES: [&str; 3] = ["shell", "child", "grandchild"];
        let reports: Vec<(bool, String)> = self.processes.iter_mut().map(Watched::report).collect();
        if reports.iter().all(|(alive, _)| *alive) {
            return;
        }
        let shell = self.processes[0].identity.pid as u32;
        let sessions = match hylla_sessions::list(socket, ASK) {
            Ok(listed) => format!(
                "{:?}",
                listed
                    .iter()
                    .map(|s| (s.session.as_str(), s.pid, s.exited.as_ref(), s.pid == shell))
                    .collect::<Vec<_>>()
            ),
            Err(e) => format!("<the daemon did not list: {e}>"),
        };
        let lines: Vec<String> = reports
            .iter()
            .enumerate()
            .map(|(i, (_, line))| format!("  {}: {line}", ROLES.get(i).unwrap_or(&"?")))
            .collect();
        panic!(
            "process tree not preserved at step `{step}`:\n{}\n  daemon sessions (name, pid, \
             exited, is_kept_shell): {sessions}",
            lines.join("\n")
        );
    }

    async fn exited(&mut self) {
        let deadline = Instant::now() + WAIT;
        loop {
            if self.processes.iter_mut().all(Watched::poll) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "X did not deliver kernel exit for every owned process: {:?}",
                self.processes
                    .iter()
                    .map(|p| (p.identity, p.exited))
                    .collect::<Vec<_>>()
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

fn quote(path: &Path) -> String {
    format!(
        "'{}'",
        path.to_str()
            .expect("UTF-8 fixture path")
            .replace('\'', "'\\''")
    )
}

struct TerminalTarget {
    tab: String,
    leaf: String,
}

async fn type_line(app: &RealApp, target: &TerminalTarget, line: &str) {
    let result = app.run_async_with(
        "const done = arguments[arguments.length - 1];
         const active = document.querySelector('[data-tab-activation][aria-pressed=\"true\"]');
         const panes = [...document.querySelectorAll('[data-pane-leaf]')]
           .filter(p => p.dataset.paneLeaf === arguments[1]);
         const inputs = panes.flatMap(p => [...p.querySelectorAll('.xterm-helper-textarea')])
           .filter(t => !t.closest('[aria-hidden=\"true\"]')
             && getComputedStyle(t).visibility === 'visible'
             && t.closest('.xterm')?.offsetParent !== null);
         if (active?.dataset.tabActivation !== arguments[0] || inputs.length !== 1) {
           done({ok:false, active:active?.dataset.tabActivation, inputs:inputs.length}); return;
         }
         const ta = inputs[0];
         ta.focus();
         if (document.activeElement !== ta) { done({ok:false, reason:'focus'}); return; }
         ta.dispatchEvent(new InputEvent('input', {data:arguments[2], inputType:'insertText', bubbles:true, cancelable:true}));
         for (const type of ['keydown','keyup']) ta.dispatchEvent(new KeyboardEvent(type,
           {key:'Enter',code:'Enter',keyCode:13,bubbles:true,cancelable:true}));
         done({ok:true});", serde_json::json!([target.tab, target.leaf, line])).await;
    assert_eq!(result["ok"], true, "owned terminal input: {result}");
}

async fn new_terminal(app: &RealApp) -> TerminalTarget {
    app.until_ok(
        "New terminal button",
        WAIT,
        "const done = arguments[arguments.length - 1];
         const make = document.querySelector('button[aria-label=\"New terminal\"]');
         if (make) { done({ok:true}); return; }
         const panel = document.querySelector('[data-panel-id=\"terminals\"]');
         if (panel && panel.getAttribute('aria-pressed') !== 'true') panel.click();
         else document.querySelector('aside[data-folded=\"true\"] > button')?.click();
         done({ok:false});",
    )
    .await;
    let before = app.run("return {tabs:[...document.querySelectorAll('[data-tab-activation]')].map(b=>b.dataset.tabActivation), leaves:[...document.querySelectorAll('[data-pane-leaf]')].map(p=>p.dataset.paneLeaf)};").await;
    assert_eq!(
        app.run(
            "document.querySelector('button[aria-label=\"New terminal\"]').click(); return true;"
        )
        .await,
        true
    );
    let state = app.until_ok("new active terminal tab", WAIT, &format!(
        "const done = arguments[arguments.length - 1];
         const before = {before};
         const tab = document.querySelector('[data-tab-activation][aria-pressed=\"true\"]');
         const panes = [...document.querySelectorAll('[data-pane-leaf]')].filter(p =>
           !before.leaves.includes(p.dataset.paneLeaf)
           && !p.closest('[aria-hidden=\"true\"]')
           && getComputedStyle(p).visibility === 'visible'
           && p.offsetParent !== null);
         const inputs = panes.length === 1 ? [...panes[0].querySelectorAll('.xterm-helper-textarea')]
           .filter(t => getComputedStyle(t).visibility === 'visible'
             && t.closest('.xterm')?.offsetParent !== null) : [];
         done({{ok: !!tab && !before.tabs.includes(tab.dataset.tabActivation)
           && panes.length === 1 && inputs.length === 1,
           id:tab?.dataset.tabActivation, leaf:panes[0]?.dataset.paneLeaf}});"
    )).await;
    TerminalTarget {
        tab: state["id"].as_str().expect("tab id").to_owned(),
        leaf: state["leaf"].as_str().expect("new visible leaf").to_owned(),
    }
}

/// The daemon shell behind a tab, named by the pid that tab's own shell
/// writes. Opening the panel can start a terminal of its own at any moment, so
/// a count of the sessions that appeared cannot tell which one is the tab's.
async fn shell_of(app: &RealApp, target: &TerminalTarget, root: &Path, socket: &Path) -> i32 {
    let nonce = uuid::Uuid::new_v4().to_string();
    let file = root.join(format!("{nonce}-shell"));
    let line = format!("printf '%s %s\\n' '{nonce}' \"$$\" > {}", quote(&file));
    let deadline = Instant::now() + WAIT;
    let pid = 'typed: loop {
        // A line typed before the shell is up can be lost; typing it again
        // only writes the same words to the same file.
        type_line(app, target, &line).await;
        let retry = Instant::now() + Duration::from_secs(3);
        while Instant::now() < retry {
            if let Ok(text) = std::fs::read_to_string(&file) {
                let words: Vec<_> = text.split_whitespace().collect();
                if words.len() == 2 && words[0] == nonce {
                    if let Ok(pid) = words[1].parse::<i32>() {
                        assert!(pid > 1);
                        break 'typed pid;
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(Instant::now() < deadline, "the tab's shell wrote no pid");
    };
    assert!(
        hylla_sessions::list(socket, ASK)
            .expect("sessions")
            .iter()
            .any(|s| s.pid == pid as u32
                && s.session.starts_with("desktop-")
                && s.exited.is_none()),
        "the tab's shell {pid} is a live daemon session"
    );
    pid
}

/// The terminal's own number, the last word of its tab's label.
async fn tab_number(app: &RealApp, tab: &str) -> String {
    let answer = app
        .run_async_with(
            "const done = arguments[arguments.length - 1];
         const tab = [...document.querySelectorAll('[data-tab-activation]')].find(t=>t.dataset.tabActivation===arguments[0]);
         const words = (tab?.getAttribute('title') ?? '').trim().split(/\\s+/);
         const n = words[words.length - 1];
         done({ok: /^[0-9]+$/.test(n ?? ''), n: n ?? null, title: tab?.getAttribute('title') ?? null});",
            serde_json::json!([tab]),
        )
        .await;
    assert_eq!(answer["ok"], true, "a numbered terminal tab: {answer}");
    answer["n"].as_str().expect("tab number").to_owned()
}

/// The tab whose label ends in the terminal's number `n`, once one shows.
async fn tab_numbered(app: &RealApp, n: &str) -> String {
    let state = app
        .until_ok(
            "restored terminal tab by its number",
            WAIT,
            &format!(
                "const done = arguments[arguments.length - 1];
         const found = [...document.querySelectorAll('[data-tab-activation]')].filter(t => {{
           const words = (t.getAttribute('title') ?? '').trim().split(/\\s+/);
           return words[words.length - 1] === {};
         }});
         done({{ok: found.length === 1, id: found[0]?.dataset.tabActivation ?? null,
           titles: [...document.querySelectorAll('[data-tab-activation]')].map(t => t.getAttribute('title'))}});",
                serde_json::to_string(n).unwrap()
            ),
        )
        .await;
    state["id"].as_str().expect("tab id").to_owned()
}

async fn fixture(app: &RealApp, root: &Path, socket: &Path) -> (Tree, String) {
    let target = new_terminal(app).await;
    let shell_pid = shell_of(app, &target, root, socket).await;
    let nonce = uuid::Uuid::new_v4().to_string();
    let folder = root.join(&nonce);
    std::fs::create_dir(&folder).expect("owned fixture folder");
    let script = folder.join("tree.sh");
    std::fs::write(&script, "trap '' HUP\nfolder=$1\nnonce=$2\nprintf '%s %s\\n' \"$nonce\" \"$$\" > \"$folder/child\"\n/bin/sleep 600 &\nprintf '%s %s\\n' \"$nonce\" \"$!\" > \"$folder/grandchild\"\nwait\n").expect("fixture script");
    let mut tree = Tree {
        processes: vec![Watched::new(shell_pid)],
    };
    // A foreground job keeps the interactive shell and its job-control group alive.
    type_line(
        app,
        &target,
        &format!(
            "printf '%s %s\\n' '{}' \"$$\" > {}; /bin/sh {} {} '{}'",
            nonce,
            quote(&folder.join("shell")),
            quote(&script),
            quote(&folder),
            nonce
        ),
    )
    .await;
    let deadline = Instant::now() + WAIT;
    for role in ["shell", "child", "grandchild"] {
        let pid = loop {
            if let Ok(text) = std::fs::read_to_string(folder.join(role)) {
                let words: Vec<_> = text.split_whitespace().collect();
                if words.len() == 2 && words[0] == nonce {
                    if let Ok(pid) = words[1].parse::<i32>() {
                        assert!(pid > 1);
                        break pid;
                    }
                }
            }
            assert!(Instant::now() < deadline, "no nonce-bound {role} pid");
            tokio::time::sleep(Duration::from_millis(100)).await;
        };
        if role == "shell" {
            assert_eq!(
                pid, shell_pid,
                "input must reach the new tab's daemon shell"
            );
            tree.processes[0].preserved();
        } else {
            tree.processes.push(Watched::new(pid));
        }
    }
    let shell = tree.processes[0].identity;
    // SAFETY: getpgid reads only each nonce-bound, watched process's group.
    let shell_group = unsafe { libc::getpgid(shell.pid) };
    let child_group = unsafe { libc::getpgid(tree.processes[1].identity.pid) };
    let grandchild_group = unsafe { libc::getpgid(tree.processes[2].identity.pid) };
    assert_eq!(shell_group, shell.pid, "interactive shell process group");
    assert_eq!(
        child_group, tree.processes[1].identity.pid,
        "foreground job leads its group"
    );
    assert_ne!(
        child_group, shell_group,
        "interactive job control separates the foreground job"
    );
    assert_eq!(
        grandchild_group, child_group,
        "grandchild stays in the foreground job group"
    );
    assert_eq!(
        shell.sid, shell.pid,
        "daemon shell must lead its own session"
    );
    for pair in tree.processes.windows(2) {
        let (id, parent) = identity(pair[1].identity.pid).expect("owned descendant");
        assert_eq!(id.sid, shell.sid);
        assert_eq!(parent, pair[0].identity.pid as u32);
    }
    assert!(hylla_sessions::list(socket, ASK)
        .expect("daemon sessions")
        .iter()
        .any(|s| s.pid == shell.pid as u32
            && s.session.starts_with("desktop-")
            && s.exited.is_none()));
    (tree, target.tab)
}

async fn click_x(app: &RealApp, tab: &str) {
    let answer = app.run_async_with(
        "const done = arguments[arguments.length - 1];
         const tab = [...document.querySelectorAll('[data-tab-activation]')].find(t=>t.dataset.tabActivation===arguments[0]);
         const x = tab?.parentElement?.querySelector('button[aria-label=\"Close tab\"]');
         if (!x) { done({ok:false}); return; } x.click(); done({ok:true});",
        serde_json::json!([tab])).await;
    assert_eq!(answer["ok"], true, "actual tab X: {answer}");
    app.until_ok("running process close confirmation", WAIT,
        "const done = arguments[arguments.length - 1];
         const d = document.querySelector('[role=\"alertdialog\"]');
         const tabs = [...document.querySelectorAll('[data-tab-activation]')].map(t=>({id:t.dataset.tabActivation, pressed:t.getAttribute('aria-pressed')}));
         done({ok: !!d && d.textContent.includes('Close Terminal?') && d.textContent.includes('Close Anyway'), dialog:d?.textContent ?? null, tabs});").await;
}

async fn dialog_button(app: &RealApp, label: &str) {
    let answer = app.run_async_with(
        "const done = arguments[arguments.length - 1];
         const button = [...document.querySelectorAll('[role=\"alertdialog\"] button')].find(b=>b.textContent.trim()===arguments[0]);
         if (!button) { done({ok:false}); return; } button.click(); done({ok:true});",
        serde_json::json!([label])).await;
    assert_eq!(answer["ok"], true, "{answer}");
    app.until_ok("confirmation gone", WAIT,
        "const done = arguments[arguments.length - 1]; done({ok:!document.querySelector('[role=\"alertdialog\"]')});").await;
}

async fn shot(app: &RealApp, directory: &Path, name: &str) {
    app.screenshot(&directory.join(format!("tab-x-{name}.png")))
        .await;
}

async fn close_tree(
    app: &RealApp,
    tree: &mut Tree,
    tab: &str,
    sibling: &str,
    shots: &Path,
    name: &str,
    socket: &Path,
) {
    shot(app, shots, &format!("{name}-before")).await;
    click_x(app, tab).await;
    shot(app, shots, &format!("{name}-confirm")).await;
    dialog_button(app, "Cancel").await;
    tree.preserved(&format!("{name}: after Cancel"), socket);
    let tabs = app.run("return [...document.querySelectorAll('[data-tab-activation]')].map(t=>t.dataset.tabActivation);").await;
    let tabs = tabs.as_array().expect("tabs");
    assert!(tabs.iter().any(|t| t == tab));
    assert!(tabs.iter().any(|t| t == sibling));
    shot(app, shots, &format!("{name}-cancel")).await;
    click_x(app, tab).await;
    dialog_button(app, "Close Anyway").await;
    tree.exited().await;
    app.until_ok("only the target tab closed", WAIT, &format!(
        "const done = arguments[arguments.length - 1];
         const ids = [...document.querySelectorAll('[data-tab-activation]')].map(t=>t.dataset.tabActivation);
         done({{ok: !ids.includes({}) && ids.includes({}), ids}});",
        serde_json::to_string(tab).unwrap(), serde_json::to_string(sibling).unwrap())).await;
    shot(app, shots, &format!("{name}-closed")).await;
}

/// Keeps the test's data dir, and with it the daemon's log, when the test
/// fails or [`KEEP_DATA_ENV`] is set, and prints where it is and what the
/// daemon and the apps said; removes it otherwise. Declared before the apps,
/// so it drops after them, once their daemons are told to stop.
struct Evidence {
    data: PathBuf,
}

/// Set to `1` to keep the data dir of a run that passes too.
const KEEP_DATA_ENV: &str = "HYLLA_REALAPP_KEEP_DATA";

impl Evidence {
    fn path(&self) -> &Path {
        &self.data
    }

    fn save(&self, name: &str, text: &str) {
        if let Err(e) = std::fs::write(self.data.join(name), text) {
            eprintln!("evidence:could not keep {name}: {e}");
        }
    }
}

impl Drop for Evidence {
    fn drop(&mut self) {
        let failed = std::thread::panicking();
        let keep = std::env::var(KEEP_DATA_ENV).is_ok_and(|v| v == "1");
        let print = std::env::var(PRINT_LOGS_ENV).is_ok_and(|v| v == "1");
        if failed || keep {
            eprintln!(
                "evidence:kept the test's data dir {} (failed={failed})",
                self.data.display()
            );
        } else if !print {
            // Best effort: a leftover temp folder is not a test result.
            let _ = std::fs::remove_dir_all(&self.data);
            return;
        }
        for name in ["sessions-daemon.log", "app-first.log", "app-second.log"] {
            let path = self.data.join(name);
            match std::fs::read_to_string(&path) {
                Ok(text) => {
                    let text = if name == "sessions-daemon.log" {
                        text
                    } else {
                        text.lines()
                            .filter(|l| l.contains("terminal sessions"))
                            .collect::<Vec<_>>()
                            .join("\n")
                    };
                    eprintln!("evidence:---- {name} ----\n{text}\nevidence:---- end {name} ----");
                }
                Err(e) => eprintln!("evidence:{name} unreadable: {e}"),
            }
        }
        if !failed && !keep {
            // Best effort: a leftover temp folder is not a test result.
            let _ = std::fs::remove_dir_all(&self.data);
        }
    }
}

/// Set to `1` to print the daemon's and the apps' logs of a run that passes,
/// then remove its data dir as usual.
const PRINT_LOGS_ENV: &str = "HYLLA_REALAPP_PRINT_LOGS";

pub async fn check() {
    let bin = real_app::wdio_bin("tab X process tree");
    // Screenshots must outlive the throwaway app and must be read by the caller.
    let shots = PathBuf::from(
        std::env::var_os(real_app::SHOT_DIR_ENV)
            .expect("NOT RUN: set HYLLA_REALAPP_SHOT_DIR to durable evidence storage"),
    );
    std::fs::create_dir_all(&shots).expect("screenshot folder");
    let evidence = Evidence {
        data: tempfile::Builder::new()
            .prefix("tx")
            .tempdir()
            .expect("short socket folder")
            .keep(),
    };
    let data = &evidence;
    let home = tempfile::tempdir().expect("private HOME");
    let socket = data.path().join(hylla_config::TERMINAL_SESSIONS_SOCKET);
    let app = RealApp::launch_in_home(&bin, data.path(), home.path()).await;
    let target = new_terminal(&app).await;
    let sibling_pid = shell_of(&app, &target, home.path(), &socket).await;
    let sibling = target.tab;
    let mut sibling_process = Watched::new(sibling_pid);
    let (mut fresh, fresh_tab) = fixture(&app, home.path(), &socket).await;
    close_tree(
        &app, &mut fresh, &fresh_tab, &sibling, &shots, "fresh", &socket,
    )
    .await;
    sibling_process.preserved();
    let (mut kept, kept_tab) = fixture(&app, home.path(), &socket).await;
    let shell = kept.processes[0].identity;
    let session = hylla_sessions::list(&socket, ASK)
        .expect("sessions")
        .into_iter()
        .find(|s| s.pid == shell.pid as u32)
        .expect("owned daemon session")
        .session;
    // A relaunch numbers its tabs afresh; a terminal keeps its own number.
    let kept_number = tab_number(&app, &kept_tab).await;
    let sibling_number = tab_number(&app, &sibling).await;
    let mut app_exit = Watched::new(app.app.pid.expect("app pid") as i32);
    app.until_ok("quit guard armed", WAIT,
        "const done = arguments[arguments.length - 1]; done({ok:document.documentElement.dataset.quitGuard==='armed'});").await;
    shot(&app, &shots, "quit-keeps-tree").await;
    // The menu's Quit ends the app by itself, and its WebDriver with it, so
    // the send may hear nothing back; the exit below is the proof.
    let sent = app
        .try_run_async_with(
            "const done = arguments[arguments.length - 1];
         window.__TAURI_INTERNALS__.invoke('plugin:event|emit',
           { event: 'wdio-native-input', payload: { input: arguments[0], report: arguments[1] } })
           .then(() => done({ ok: true }), (e) => done({ ok: false, error: String(e) }));",
            serde_json::json!([
                {"kind":"quit_menu_item"},
                data.path().join("quit.json").display().to_string()
            ]),
        )
        .await;
    if let Ok(sent) = &sent {
        assert_ne!(sent["ok"], false, "{sent}");
    }
    let deadline = Instant::now() + WAIT;
    while !app_exit.poll() {
        // A page on its way out may not answer; only a dialog it shows counts.
        let dialog = app
            .try_run_async_with(
                "const done = arguments[arguments.length - 1];
             done({asked: !!document.querySelector('[role=\"alertdialog\"]')});",
                serde_json::json!([]),
            )
            .await;
        if let Ok(dialog) = &dialog {
            assert_ne!(dialog["asked"], true, "the quit showed a dialog");
        }
        assert!(
            Instant::now() < deadline,
            "the menu's Quit did not end the app; sending said {sent:?}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // The relaunch removes the first launch's own log before it starts.
    data.save("app-first.log", &app.app.output());
    kept.preserved("after Quit, before relaunch", &socket);
    assert!(hylla_sessions::list(&socket, ASK)
        .expect("sessions after Quit")
        .iter()
        .any(|s| s.session == session && s.pid == shell.pid as u32 && s.exited.is_none()));
    let mut before = app.end().await;
    before.pid = None;
    let again = RealApp::relaunch(&bin, data.path(), before).await;
    data.save("app-second.log", &again.app.output());
    kept.preserved("after relaunch", &socket);
    assert!(hylla_sessions::list(&socket, ASK)
        .expect("sessions after relaunch")
        .iter()
        .any(|s| s.session == session && s.pid == shell.pid as u32 && s.exited.is_none()));
    let kept_tab = tab_numbered(&again, &kept_number).await;
    let sibling = tab_numbered(&again, &sibling_number).await;
    // The relaunched app opens on a terminal of its own; the person picks the
    // kept tab and closes it once its terminal shows.
    again
        .until_ok(
            "restored terminal shown",
            WAIT,
            &format!(
                "const done = arguments[arguments.length - 1];
         const kept = [...document.querySelectorAll('[data-tab-activation]')].find(t => t.dataset.tabActivation === {0});
         if (kept && kept.getAttribute('aria-pressed') !== 'true') kept.click();
         const active = document.querySelector('[data-tab-activation][aria-pressed=\"true\"]');
         const inputs = [...document.querySelectorAll('[data-pane-leaf]')]
           .filter(p => !p.closest('[aria-hidden=\"true\"]') && p.offsetParent !== null)
           .flatMap(p => [...p.querySelectorAll('.xterm-helper-textarea')])
           .filter(t => t.closest('.xterm')?.offsetParent !== null);
         done({{ok: active?.dataset.tabActivation === {0} && inputs.length === 1,
           active: active?.dataset.tabActivation ?? null, inputs: inputs.length}});",
                serde_json::to_string(&kept_tab).unwrap()
            ),
        )
        .await;
    close_tree(
        &again,
        &mut kept,
        &kept_tab,
        &sibling,
        &shots,
        "relaunched",
        &socket,
    )
    .await;
    sibling_process.preserved();
    data.save("app-second.log", &again.app.output());
}
