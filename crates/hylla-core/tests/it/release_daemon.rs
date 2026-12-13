//! The proof, on a real release build of the desktop app's daemon program, that a panic at the
//! core's start costs only the host: the daemon still answers, opens a terminal that shows back
//! one typed line, and keeps its pid.
//!
//! Each check is ignored in an ordinary run: it needs a program the parent built.
//! - The proof and its control take the program built with the app's `start-fault` feature,
//!   named by [`FAULT_BUILD`].
//! - The shipped check takes the program built without it, named by [`SHIPPED_BUILD`].
//!
//! To repeat the proof, from the checkout's root, with `<out>` a build folder:
//! 1. Build the fault program: `cargo build --manifest-path app/src-tauri/Cargo.toml
//!    --target-dir <out> --release --locked --features start-fault,tauri/custom-protocol
//!    --bin hylla-sessions`.
//! 2. Run the proof, then the control, with `HYLLA_CORE_RELEASE_FAULT_DAEMON` set to
//!    `<out>/release/hylla-sessions`: `cargo test --locked -p hylla-core --test it --
//!    --ignored --exact release_daemon::<the test's name> --nocapture`.
//! 3. Build the shipped program: the first command without `start-fault`. It replaces the fault
//!    program, so none is left in the folder.
//! 4. Run the shipped check the same way, with `HYLLA_CORE_RELEASE_SHIPPED_DAEMON` set to that
//!    path, or to the daemon program inside a built app bundle.
//!
//! Each check starts its own daemon from that program, on a socket in a temporary folder, and
//! ends only that child, through the handle it holds. Every wait is bounded and names what it
//! waits for. Each fact that holds prints one line.

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use hylla_core::{Outcome, open_and_type};
use hylla_sessions::{Client, ClientError, Event, Open, dismiss, identify, list};

/// Names the daemon program built with the `start-fault` feature.
const FAULT_BUILD: &str = "HYLLA_CORE_RELEASE_FAULT_DAEMON";
/// Names the daemon program built as it ships, without that feature.
const SHIPPED_BUILD: &str = "HYLLA_CORE_RELEASE_SHIPPED_DAEMON";
/// The variable that makes the core's start panic in the fault build.
const FAULT_VAR: &str = "HYLLA_CORE_START_FAULT";
/// The value of [`FAULT_VAR`] that makes it panic.
const FAULT_PANIC: &str = "panic";
/// The words of the fault's own panic.
const FAULT_WORDS: &str = "the start fault panics the host's start";
/// The line the daemon writes when its core's start panicked.
const PANICKED: &str = "hylla-core: host did not start; serving without it: the start panicked";
/// The start of the line the host writes once it has started.
const HOST_STARTED: &str = "hylla-core: host started;";
/// The words of the catch's line, which every build of the daemon program holds.
const CATCH_WORDS: &str = "serving without it: the start panicked";

/// The failure bound of every wait. A passing check never waits this long. A wait that reads
/// from the daemon may run one [`CALL`] past it, since each read blocks up to that long.
const BOUND: Duration = Duration::from_secs(10);
/// The bound each call to the daemon gets.
const CALL: Duration = Duration::from_secs(5);
/// The bounds the daemon holds each client to.
const BOUNDS: [&str; 6] = [
    "--client-write-timeout-ms",
    "2000",
    "--open-timeout-ms",
    "2000",
    "--input-timeout-ms",
    "2000",
];
/// The terminal the proof opens.
const SESSION: &str = "release-proof";
/// The line the proof types. Only the shell's arithmetic prints [`ANSWER`], so the typed line's
/// own echo is not taken for its result.
const LINE: &[u8] = b"echo release-proof-$((40+2))";
/// What the shell prints for [`LINE`].
const ANSWER: &str = "release-proof-42";

/// The program the variable `name` names, as a real path. It must be absolute, and outside
/// `/Applications` and the home folder, so a check never reads or starts an installed app's
/// program.
fn program(name: &str) -> PathBuf {
    let named = std::env::var_os(name)
        .unwrap_or_else(|| panic!("{name} must name the daemon program of a release build"));
    assert!(
        Path::new(&named).is_absolute(),
        "{name} must be an absolute path: {}",
        Path::new(&named).display()
    );
    let real = fs::canonicalize(&named)
        .unwrap_or_else(|e| panic!("{name}={}: {e}", Path::new(&named).display()));
    let home = std::env::var_os("HOME").map(PathBuf::from);
    assert!(
        !real.starts_with("/Applications")
            && !home.is_some_and(|home| !home.as_os_str().is_empty() && real.starts_with(home)),
        "{name} must name a program in a build folder, not under /Applications or the home \
         folder: {}",
        real.display()
    );
    real
}

/// Whether the bytes of `program` hold `words`.
fn holds(program: &Path, words: &str) -> bool {
    let bytes = fs::read(program).unwrap_or_else(|e| panic!("read {}: {e}", program.display()));
    bytes
        .windows(words.len())
        .any(|window| window == words.as_bytes())
}

/// Whether a line of `log` starts with `start`.
fn has_line_starting(log: &[String], start: &str) -> bool {
    log.iter().any(|line| line.starts_with(start))
}

/// How many lines of `log` are `line`.
fn count_lines(log: &[String], line: &str) -> usize {
    log.iter().filter(|seen| seen.as_str() == line).count()
}

/// One fact that held.
fn fact(said: &str) {
    println!("ok: {said}");
}

/// A daemon started from a release program, with its log read line by line. Ended when the check
/// leaves, however it leaves; the terminal it opened is dismissed first.
struct Started {
    child: Child,
    socket: PathBuf,
    /// Whether the check opened [`SESSION`] and has not ended it yet.
    opened: bool,
    lines: mpsc::Receiver<String>,
    seen: Vec<String>,
}

impl Started {
    /// Starts `program` serving `socket`, with the start fault on when `fault` is.
    fn new(program: &Path, socket: &Path, fault: bool) -> Self {
        let mut command = Command::new(program);
        command
            .arg("serve")
            .arg("--socket")
            .arg(socket)
            .args(BOUNDS)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        if fault {
            command.env(FAULT_VAR, FAULT_PANIC);
        } else {
            command.env_remove(FAULT_VAR);
        }
        let mut child = command
            .spawn()
            .unwrap_or_else(|e| panic!("start {}: {e}", program.display()));
        let stderr = child.stderr.take().expect("piped stderr");
        let (tx, lines) = mpsc::channel();
        // Reads the log to its end, so the daemon never waits on a full pipe.
        thread::spawn(move || {
            for line in BufReader::new(stderr).lines() {
                let Ok(line) = line else { break };
                // The receiver is gone only once the check has ended.
                let _ = tx.send(line);
            }
        });
        Self {
            child,
            socket: socket.to_path_buf(),
            opened: false,
            lines,
            seen: Vec::new(),
        }
    }

    /// Waits for the first line of the log that starts with `wanted`.
    fn wait_for(&mut self, wanted: &str) {
        let deadline = Instant::now() + BOUND;
        loop {
            match self
                .lines
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                Ok(line) => {
                    let found = line.starts_with(wanted);
                    self.seen.push(line);
                    if found {
                        return;
                    }
                }
                Err(e) => panic!(
                    "waited {BOUND:?} for {wanted:?} in the daemon's log ({e}): {:#?}",
                    self.seen
                ),
            }
        }
    }

    /// Ends the daemon and returns its whole log.
    fn end(mut self) -> Vec<String> {
        self.stop();
        let deadline = Instant::now() + BOUND;
        loop {
            match self
                .lines
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                Ok(line) => self.seen.push(line),
                Err(mpsc::RecvTimeoutError::Disconnected) => return std::mem::take(&mut self.seen),
                Err(mpsc::RecvTimeoutError::Timeout) => panic!(
                    "the daemon's log stayed open {BOUND:?} after it ended: {:#?}",
                    self.seen
                ),
            }
        }
    }

    fn stop(&mut self) {
        if self.opened {
            // Hangs up the shell the check opened; a daemon that cannot answer ends it with
            // its own end below.
            let _ = dismiss(&self.socket, SESSION, Duration::ZERO, CALL);
            self.opened = false;
        }
        // Already gone is fine; a kill that fails otherwise leaves nothing to do.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        self.stop();
    }
}

fn socket_dir() -> tempfile::TempDir {
    // Short: a unix socket path is capped near 104 bytes on macOS.
    tempfile::Builder::new()
        .prefix("rd")
        .tempdir()
        .expect("tempdir")
}

/// A plain shell started in `folder`, whose home is `folder` too, so it reads and writes
/// nothing outside the temporary folder.
fn shell(folder: &Path) -> Open {
    let folder = folder.to_str().expect("a utf-8 folder");
    Open {
        session: SESSION.into(),
        argv: vec!["/bin/sh".into()],
        cwd: Some(folder.into()),
        env: vec![
            ("PS1".into(), "$ ".into()),
            ("TERM".into(), "dumb".into()),
            ("HOME".into(), folder.into()),
            ("HISTFILE".into(), "/dev/null".into()),
        ],
        cols: 80,
        rows: 24,
        ring_bytes: 64 * 1024,
        space: None,
        name: None,
        name_max_chars: None,
        requested_space: None,
    }
}

/// Reads `client`'s output, its replay first, until `needle` appears.
fn read_until(client: &mut Client, needle: &str) {
    let deadline = Instant::now() + BOUND;
    let mut seen = Vec::new();
    loop {
        let text = String::from_utf8_lossy(&seen).into_owned();
        if text.contains(needle) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "waited {BOUND:?} for the shell to print {needle:?}; it printed {text:?}"
        );
        match client.next_event() {
            Ok(Event::Output(bytes)) => seen.extend(bytes),
            Ok(Event::Exit(exit)) => panic!("the shell ended ({exit:?}) before {needle:?}"),
            Ok(dropped @ Event::InputDropped { .. }) => {
                panic!("waiting for {needle:?}: {dropped:?}")
            }
            Err(ClientError::NoReply { .. }) => {}
            Err(e) => panic!("waiting for {needle:?}: {e}"),
        }
    }
}

/// Ends the shell `client` is attached to, so no shell outlives the check.
fn end_shell(mut client: Client) {
    client.close().expect("ask the daemon to end the shell");
    let deadline = Instant::now() + BOUND;
    loop {
        assert!(
            Instant::now() < deadline,
            "waited {BOUND:?} for the shell to end"
        );
        match client.next_event() {
            Ok(Event::Exit(_)) => return,
            Ok(_) | Err(ClientError::NoReply { .. }) => {}
            Err(e) => panic!("waiting for the shell to end: {e}"),
        }
    }
}

/// The proof: with the start fault on, the core's start panics, and the daemon still answers,
/// opens a terminal that shows back a typed line, and keeps its pid.
#[test]
#[ignore = "needs HYLLA_CORE_RELEASE_FAULT_DAEMON naming a release daemon built with start-fault"]
fn a_release_daemon_serves_on_when_its_core_start_panics() {
    let program = program(FAULT_BUILD);
    assert!(
        holds(&program, FAULT_VAR),
        "{} holds no start fault: it is not the build with start-fault",
        program.display()
    );
    fact("the program holds the start fault");

    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let folder = fs::canonicalize(dir.path()).expect("the folder's real path");
    let mut daemon = Started::new(&program, &socket, true);
    let pid = daemon.child.id();

    daemon.wait_for(PANICKED);
    assert!(
        !has_line_starting(&daemon.seen, HOST_STARTED),
        "a host started although its start panicked: {:#?}",
        daemon.seen
    );
    fact("the log says the start panicked and the daemon serves without the host");

    let before = identify(&socket, CALL)
        .unwrap_or_else(|e| panic!("identify after the panic: {e}: {:#?}", daemon.seen));
    assert_eq!(before.pid, pid, "another process answers on the socket");
    fact(&format!("identify answers, pid {pid}"));

    daemon.opened = true;
    let outcome = open_and_type(&socket, shell(&folder), LINE, CALL);
    assert_eq!(outcome, Outcome::Typed, "{outcome}");
    let mut client = Client::attach(&socket, SESSION, CALL)
        .unwrap_or_else(|e| panic!("attach to the opened terminal: {e}"));
    read_until(&mut client, ANSWER);
    let listed = list(&socket, CALL).unwrap_or_else(|e| panic!("list: {e}"));
    assert!(
        listed.iter().any(|one| one.session == SESSION),
        "the opened terminal is not listed: {listed:#?}"
    );
    fact("a terminal opens, shows the typed line back and runs it");

    let after = identify(&socket, CALL).unwrap_or_else(|e| panic!("identify at the end: {e}"));
    assert_eq!(after.pid, pid, "the daemon's pid changed");
    let ended = daemon.child.try_wait().expect("the daemon's state");
    assert!(ended.is_none(), "the daemon ended: {ended:?}");
    fact(&format!("the pid is the same before and after: {pid}"));

    end_shell(client);
    daemon.opened = false;
    let log = daemon.end();
    assert_eq!(count_lines(&log, PANICKED), 1, "{log:#?}");
    assert!(
        log.iter().any(|line| line.contains(FAULT_WORDS)),
        "the panic was not the start fault's own: {log:#?}"
    );
    assert!(
        !has_line_starting(&log, HOST_STARTED),
        "a host started although its start panicked: {log:#?}"
    );
    fact("the whole log holds one catch line, the fault's own panic, and no started host");
}

/// The control: the same program with the start fault off starts its host, so the proof cannot
/// pass by a host that never starts.
#[test]
#[ignore = "needs HYLLA_CORE_RELEASE_FAULT_DAEMON naming a release daemon built with start-fault"]
fn the_same_release_daemon_starts_its_host_with_the_fault_off() {
    let program = program(FAULT_BUILD);
    assert!(
        holds(&program, FAULT_VAR),
        "{} holds no start fault: it is not the build with start-fault",
        program.display()
    );
    fact("the program holds the start fault");
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let mut daemon = Started::new(&program, &socket, false);
    let pid = daemon.child.id();

    daemon.wait_for(HOST_STARTED);
    fact("the log says the host started");

    let identity =
        identify(&socket, CALL).unwrap_or_else(|e| panic!("identify with the host: {e}"));
    assert_eq!(identity.pid, pid, "another process answers on the socket");
    fact(&format!("identify answers, pid {pid}"));

    let log = daemon.end();
    let panicked = log
        .iter()
        .any(|line| line.contains(CATCH_WORDS) || line.contains(FAULT_WORDS));
    assert!(!panicked, "the start panicked with the fault off: {log:#?}");
    fact("no line says the start panicked");
}

/// The shipped build holds no start fault: neither the variable's name nor the fault's panic. It
/// does hold the catch's words, so the check reads a daemon program of this core.
#[test]
#[ignore = "needs HYLLA_CORE_RELEASE_SHIPPED_DAEMON naming a release daemon built without start-fault"]
fn the_shipped_release_daemon_holds_no_start_fault() {
    let program = program(SHIPPED_BUILD);
    assert!(
        holds(&program, CATCH_WORDS),
        "{} holds no catch of the core's start: it is not this core's daemon program",
        program.display()
    );
    fact("the program holds the catch of the core's start");
    assert!(
        !holds(&program, FAULT_VAR) && !holds(&program, FAULT_WORDS),
        "{} holds the start fault: it was built with start-fault",
        program.display()
    );
    fact("the program holds no start fault");
}
