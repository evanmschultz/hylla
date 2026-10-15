//! The one way to quit Hylla without asking: an install tool's "update now".
//!
//! Every quit a person starts goes through the app's own close guard. An
//! update has to quit the app while nobody may be at the keyboard, so the app
//! listens on a socket in its data directory for exactly one request,
//! `update_now`, and on it shows "Updating Hylla…", records who asked, and
//! quits. The terminal-session daemon is left running, so every shell lives
//! on into the updated app.
//!
//! A request that is refused, however it fails, quits nothing and leaves one
//! audit line.
//!
//! WHO CAN ASK: the socket and the token file are the user's alone (0600, in
//! the user's own data directory), and the peer must be the same user, checked
//! by the kernel's own credentials. So the boundary is "a process of this
//! user", not "the install tool": any program the user runs could read the
//! token as the tool does. What the token adds is that a request names THIS
//! launch, read from the file this launch wrote, so nothing replayed from an
//! earlier launch is honoured. What makes it safe to offer is that the quit
//! keeps every terminal, and that every request, honoured or refused, is
//! recorded with the asking process's pid and program.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::Emitter;

/// The socket the request comes in on, beside the app's other state.
pub const SOCKET_FILE: &str = "app-control.sock";
/// This launch's token, which a request must carry.
pub const TOKEN_FILE: &str = "app-control.token";
/// Every request, honoured or refused, one JSON object per line.
pub const AUDIT_FILE: &str = "app-control-audit.jsonl";
/// Told to every window when an update quits the app, so it says so.
pub const UPDATING_EVENT: &str = "hylla:updating";
/// The one action this socket honours.
pub const UPDATE_NOW: &str = "update_now";

/// A request is one line of JSON; a longer one is refused, never read on.
const LINE_MAX: u64 = 4096;
/// The longest an asker may hold the quit for the notice. The quit holds the
/// listener's one thread; a longer wait is refused, never shortened.
pub const NOTICE_MAX_MS: u64 = 10_000;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    action: String,
    token: String,
    /// Who is asking, in the asker's own words, for the record.
    requester: String,
    /// How long the app may wait for its windows to show the notice.
    notice_ms: u64,
}

/// The answer, one line of JSON.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Reply {
    pub ok: bool,
    /// This app's pid, which the asker waits on to be gone.
    pub pid: Option<u32>,
    /// Whether a window said it showed "Updating Hylla…" before the quit.
    pub notice_shown: Option<bool>,
    pub error: Option<String>,
}

impl Reply {
    fn refused(why: impl Into<String>) -> Self {
        Self {
            ok: false,
            pid: None,
            notice_shown: None,
            error: Some(why.into()),
        }
    }
}

/// The asking process, as the kernel reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Peer {
    pub uid: u32,
    pub pid: Option<u32>,
    pub exe: Option<String>,
}

/// One line of the audit file.
#[derive(Debug, Serialize)]
struct Record<'a> {
    id: String,
    at_ms: u128,
    action: &'a str,
    outcome: &'a str,
    why: Option<&'a str>,
    requester: Option<&'a str>,
    /// `None` when the kernel could not name the asker.
    peer: Option<&'a Peer>,
    notice_shown: Option<bool>,
}

/// What decides a request, apart from the app it quits.
pub struct Gate {
    token: String,
    uid: u32,
    audit: PathBuf,
}

/// What a request comes to.
#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Quit, waiting this long for the notice; the requester is recorded.
    Quit {
        notice: Duration,
        requester: String,
    },
    Refused(String),
}

impl Gate {
    /// Writes a fresh token for this launch into `data_root`, readable by
    /// this user alone, replacing any earlier launch's.
    ///
    /// # Errors
    /// The token cannot be made or written.
    pub fn new(data_root: &Path) -> Result<Self, String> {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).map_err(|e| format!("no random token: {e}"))?;
        let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let path = data_root.join(TOKEN_FILE);
        let staged = data_root.join(format!("{TOKEN_FILE}.{}", std::process::id()));
        let written = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&staged)
            .and_then(|mut f| f.write_all(token.as_bytes()))
            .and_then(|()| std::fs::rename(&staged, &path));
        if let Err(e) = written {
            // The staged file may or may not exist; it holds nothing secret yet
            // that the failure did not already lose.
            let _ = std::fs::remove_file(&staged);
            return Err(format!("the update token {}: {e}", path.display()));
        }
        Ok(Self {
            token,
            // SAFETY: geteuid(2) cannot fail.
            uid: unsafe { libc::geteuid() },
            audit: data_root.join(AUDIT_FILE),
        })
    }

    /// Decides `line` from `peer`, recording it. A refusal names why.
    pub fn judge(&self, line: &str, peer: &Peer) -> Verdict {
        let verdict = self.decide(line, peer);
        let (outcome, why, requester) = match &verdict {
            Verdict::Quit { requester, .. } => ("accepted", None, Some(requester.as_str())),
            Verdict::Refused(why) => ("refused", Some(why.as_str()), None),
        };
        self.record(outcome, why, requester, Some(peer), None);
        verdict
    }

    /// Refuses a request that never reached [`Self::judge`], recording it.
    fn refuse(&self, why: String, peer: Option<&Peer>) -> Verdict {
        self.record("refused", Some(&why), None, peer, None);
        Verdict::Refused(why)
    }

    fn decide(&self, line: &str, peer: &Peer) -> Verdict {
        if peer.uid != self.uid {
            return Verdict::Refused(format!(
                "uid {} asked; only this app's own user, uid {}, may",
                peer.uid, self.uid
            ));
        }
        let request: Request = match serde_json::from_str(line) {
            Ok(r) => r,
            Err(e) => return Verdict::Refused(format!("not a request: {e}")),
        };
        if request.action != UPDATE_NOW {
            return Verdict::Refused(format!(
                "{:?} is not an action this app takes; only {UPDATE_NOW:?}",
                request.action
            ));
        }
        if !same(request.token.as_bytes(), self.token.as_bytes()) {
            return Verdict::Refused(format!(
                "the token is not this launch's; read it from {TOKEN_FILE}"
            ));
        }
        if request.requester.trim().is_empty() {
            return Verdict::Refused("the request names no requester".into());
        }
        if request.notice_ms > NOTICE_MAX_MS {
            return Verdict::Refused(format!(
                "notice_ms {} is longer than an update may hold the quit, {NOTICE_MAX_MS} ms",
                request.notice_ms
            ));
        }
        Verdict::Quit {
            notice: Duration::from_millis(request.notice_ms),
            requester: request.requester,
        }
    }

    /// Appends one record. A record that cannot be written is logged: the
    /// request it describes was already decided.
    fn record(
        &self,
        outcome: &str,
        why: Option<&str>,
        requester: Option<&str>,
        peer: Option<&Peer>,
        notice_shown: Option<bool>,
    ) {
        let record = Record {
            id: uuid::Uuid::new_v4().to_string(),
            at_ms: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0),
            action: UPDATE_NOW,
            outcome,
            why,
            requester,
            peer,
            notice_shown,
        };
        let line = match serde_json::to_string(&record) {
            Ok(line) => line,
            Err(e) => {
                log::error!("update now: the audit record could not be written: {e}");
                return;
            }
        };
        log::warn!("update now: {line}");
        let appended = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(&self.audit)
            .and_then(|mut f| writeln!(f, "{line}"));
        if let Err(e) = appended {
            log::error!(
                "update now: the audit file {} was not written: {e}",
                self.audit.display()
            );
        }
    }
}

/// Equal bytes, compared in time that does not depend on where they differ.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// The kernel's word on who is at the other end of `stream`.
fn peer(stream: &UnixStream) -> Result<Peer, String> {
    use std::os::fd::AsRawFd;
    let fd = stream.as_raw_fd();
    let (mut uid, mut gid) = (0, 0);
    // SAFETY: both pointers are to live locals, as getpeereid(3) needs.
    if unsafe { libc::getpeereid(fd, &mut uid, &mut gid) } == -1 {
        return Err(format!(
            "the asker's user is unknown: {}",
            std::io::Error::last_os_error()
        ));
    }
    let pid = peer_pid(fd);
    Ok(Peer {
        uid,
        pid,
        exe: pid.and_then(program_of),
    })
}

#[cfg(target_os = "macos")]
fn peer_pid(fd: std::os::fd::RawFd) -> Option<u32> {
    let mut pid: libc::pid_t = 0;
    let mut len = std::mem::size_of::<libc::pid_t>() as libc::socklen_t;
    // SAFETY: `pid` and `len` are live locals of the sizes passed.
    let got = unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_LOCAL,
            libc::LOCAL_PEERPID,
            (&raw mut pid).cast(),
            &mut len,
        )
    };
    (got == 0).then(|| u32::try_from(pid).ok()).flatten()
}

#[cfg(not(target_os = "macos"))]
fn peer_pid(_fd: std::os::fd::RawFd) -> Option<u32> {
    None
}

#[cfg(target_os = "macos")]
fn program_of(pid: u32) -> Option<String> {
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: `buf` is a live buffer of the length passed.
    let n = unsafe {
        libc::proc_pidpath(
            i32::try_from(pid).ok()?,
            buf.as_mut_ptr().cast(),
            u32::try_from(buf.len()).ok()?,
        )
    };
    let n = usize::try_from(n).ok().filter(|n| *n > 0)?;
    Some(String::from_utf8_lossy(&buf[..n]).into_owned())
}

#[cfg(not(target_os = "macos"))]
fn program_of(_pid: u32) -> Option<String> {
    None
}

/// Set once an update is quitting the app.
static UPDATING: AtomicBool = AtomicBool::new(false);

/// Whether an update is quitting the app now: a quit meanwhile, Cmd-Q or the
/// Dock's, goes through without asking (`quit_guard`).
pub fn updating() -> bool {
    UPDATING.load(Ordering::SeqCst)
}

/// Raised by a window once it shows the notice.
static SHOWN: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

/// A window showed "Updating Hylla…"; the quit may go on.
pub fn shown() {
    let (shown, said) = &SHOWN;
    *shown.lock().unwrap_or_else(PoisonError::into_inner) = true;
    said.notify_all();
}

fn wait_shown(within: Duration) -> bool {
    let (shown, said) = &SHOWN;
    let guard = shown.lock().unwrap_or_else(PoisonError::into_inner);
    let (guard, _) = said
        .wait_timeout_while(guard, within, |shown| !*shown)
        .unwrap_or_else(PoisonError::into_inner);
    *guard
}

/// Starts listening for an update in `data_root`, on a thread of its own.
/// `io` bounds how long one asker may take to send its line.
///
/// # Errors
/// The token, the socket, or the thread cannot be made: nothing can then quit
/// the app without asking, and an install tool hears that no one listens.
pub fn install<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    data_root: &Path,
    io: Duration,
) -> Result<(), String> {
    listen(data_root, io, TauriQuit(app.clone()))
}

/// What an honoured request does to the app: everything else about a request
/// is decided before either runs.
pub trait Quit: Send + 'static {
    /// Tells every window an update, asked by `requester`, quits the app.
    fn announce(&self, requester: &str);
    /// Ends the app.
    fn exit(&self);
}

struct TauriQuit<R: tauri::Runtime>(tauri::AppHandle<R>);

impl<R: tauri::Runtime> Quit for TauriQuit<R> {
    fn announce(&self, requester: &str) {
        if let Err(e) = self.0.emit(UPDATING_EVENT, requester) {
            log::error!("update now: the windows were not told: {e}");
        }
    }

    fn exit(&self) {
        self.0.exit(0);
    }
}

/// Listens on the socket in `data_root` from a thread of its own until one
/// request is honoured, which `quit` then carries out.
fn listen(data_root: &Path, io: Duration, quit: impl Quit) -> Result<(), String> {
    let gate = Gate::new(data_root)?;
    let socket = data_root.join(SOCKET_FILE);
    // A socket left by an earlier launch of this data directory, which this
    // launch has claimed: nothing else listens on it.
    if let Ok(meta) = std::fs::symlink_metadata(&socket) {
        if !meta.file_type().is_socket() {
            return Err(format!(
                "{} is not a socket; it is left as it is, and nothing can ask this app to update",
                socket.display()
            ));
        }
        std::fs::remove_file(&socket)
            .map_err(|e| format!("the old update socket {}: {e}", socket.display()))?;
    }
    let listener = UnixListener::bind(&socket)
        .map_err(|e| format!("the update socket {}: {e}", socket.display()))?;
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("the update socket {}: {e}", socket.display()))?;
    std::thread::Builder::new()
        .name("hylla-update-now".into())
        .spawn(move || {
            for stream in listener.incoming() {
                match stream {
                    Ok(stream) => {
                        if serve(&quit, &gate, stream, io) {
                            return;
                        }
                    }
                    Err(e) => log::warn!("update now: a connection failed: {e}"),
                }
            }
        })
        .map_err(|e| format!("the update listener's thread: {e}"))?;
    Ok(())
}

/// Answers one asker; true once the app is quitting.
fn serve(quit: &impl Quit, gate: &Gate, mut stream: UnixStream, io: Duration) -> bool {
    let answer = |stream: &mut UnixStream, reply: &Reply| {
        let sent = serde_json::to_string(reply)
            .map_err(std::io::Error::other)
            .and_then(|line| writeln!(stream, "{line}"));
        if let Err(e) = sent {
            log::warn!("update now: the asker was not answered: {e}");
        }
    };
    if let Err(e) = stream
        .set_read_timeout(Some(io))
        .and_then(|()| stream.set_write_timeout(Some(io)))
    {
        log::warn!("update now: a connection could not be bounded, so it is dropped: {e}");
        return false;
    }
    let peer = match peer(&stream) {
        Ok(peer) => peer,
        Err(why) => {
            gate.refuse(why.clone(), None);
            answer(&mut stream, &Reply::refused(why));
            return false;
        }
    };
    let mut line = String::new();
    let read = match stream.try_clone() {
        Ok(reading) => BufReader::new(reading)
            .take(LINE_MAX)
            .read_line(&mut line)
            .map_err(|e| e.to_string()),
        Err(e) => Err(e.to_string()),
    };
    let verdict = match read {
        Ok(_) if !line.ends_with('\n') => gate.refuse(
            format!("a request is one line of JSON under {LINE_MAX} bytes, ended by a newline"),
            Some(&peer),
        ),
        Ok(_) => gate.judge(line.trim_end(), &peer),
        Err(e) => gate.refuse(format!("the request could not be read: {e}"), Some(&peer)),
    };
    let (notice, requester) = match verdict {
        Verdict::Quit { notice, requester } => (notice, requester),
        Verdict::Refused(why) => {
            answer(&mut stream, &Reply::refused(why));
            return false;
        }
    };
    UPDATING.store(true, Ordering::SeqCst);
    quit.announce(&requester);
    let shown = wait_shown(notice);
    gate.record("quitting", None, Some(&requester), Some(&peer), Some(shown));
    answer(
        &mut stream,
        &Reply {
            ok: true,
            pid: Some(std::process::id()),
            notice_shown: Some(shown),
            error: None,
        },
    );
    quit.exit();
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn me() -> Peer {
        Peer {
            // SAFETY: geteuid(2) cannot fail.
            uid: unsafe { libc::geteuid() },
            pid: Some(std::process::id()),
            exe: Some("/bin/tool".into()),
        }
    }

    fn request(token: &str) -> String {
        serde_json::json!({
            "action": UPDATE_NOW,
            "token": token,
            "requester": "stable-install (test)",
            "notice_ms": 1500,
        })
        .to_string()
    }

    fn audit(dir: &Path) -> Vec<serde_json::Value> {
        std::fs::read_to_string(dir.join(AUDIT_FILE))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).expect("an audit line"))
            .collect()
    }

    /// The token is this user's alone, and only a request carrying it, from
    /// this user, asking exactly `update_now`, quits; each is recorded.
    #[test]
    fn only_this_launchs_token_from_this_user_quits_and_every_ask_is_recorded() {
        let dir = tempfile::tempdir().expect("tempdir");
        let gate = Gate::new(dir.path()).expect("a gate");
        let token_file = dir.path().join(TOKEN_FILE);
        let mode = std::fs::metadata(&token_file)
            .expect("token")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "the token is readable by others");
        let token = std::fs::read_to_string(&token_file).expect("token");
        assert_eq!(token.len(), 64);

        assert_eq!(
            gate.judge(&request(&token), &me()),
            Verdict::Quit {
                notice: Duration::from_millis(1500),
                requester: "stable-install (test)".into()
            }
        );
        let stranger = Peer {
            uid: me().uid + 1,
            ..me()
        };
        let refusals = [
            gate.judge(&request(&token), &stranger),
            gate.judge(&request(&"0".repeat(64)), &me()),
            gate.judge(&request(""), &me()),
            gate.judge(&request(&token).replace(UPDATE_NOW, "quit_now"), &me()),
            gate.judge("quit", &me()),
            gate.judge(
                &request(&token).replace("stable-install (test)", " "),
                &me(),
            ),
        ];
        for refused in &refusals {
            assert!(matches!(refused, Verdict::Refused(_)), "{refused:?}");
        }
        // A later launch's gate makes a new token; the old one no longer quits.
        let later = Gate::new(dir.path()).expect("a later gate");
        assert!(matches!(
            later.judge(&request(&token), &me()),
            Verdict::Refused(_)
        ));

        let lines = audit(dir.path());
        let outcomes: Vec<&str> = lines
            .iter()
            .map(|l| l["outcome"].as_str().expect("an outcome"))
            .collect();
        assert_eq!(
            outcomes,
            [
                "accepted", "refused", "refused", "refused", "refused", "refused", "refused",
                "refused"
            ]
        );
        assert_eq!(lines[0]["requester"], "stable-install (test)");
        assert_eq!(lines[0]["peer"]["pid"], std::process::id());
        assert_eq!(lines[0]["peer"]["exe"], "/bin/tool");
        assert!(
            lines
                .iter()
                .all(|l| l["id"].as_str().is_some_and(|id| id.len() == 36)),
            "every record carries a uuid"
        );
        let text = std::fs::read_to_string(dir.path().join(AUDIT_FILE)).expect("audit");
        assert!(!text.contains(&token), "the token reached the audit file");
    }

    /// What a quit did, for a test to read: who was announced, and whether
    /// the app was ended.
    #[derive(Clone, Default)]
    struct Recorded(std::sync::Arc<Mutex<Vec<String>>>);

    impl Quit for Recorded {
        fn announce(&self, requester: &str) {
            self.0
                .lock()
                .expect("record")
                .push(format!("announce {requester}"));
        }

        fn exit(&self) {
            self.0.lock().expect("record").push("exit".into());
        }
    }

    impl Recorded {
        fn seen(&self) -> Vec<String> {
            self.0.lock().expect("record").clone()
        }
    }

    /// Sends `bytes` over the real socket in `dir`, then closes the sending
    /// side, and reads the one-line answer. The send runs on its own thread:
    /// a line too long is refused before it is all read, and the send may
    /// then fail, which is the listener's doing and not the test's concern.
    fn ask(dir: &Path, bytes: Vec<u8>) -> Reply {
        let stream = UnixStream::connect(dir.join(SOCKET_FILE)).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .expect("bound the read");
        let mut sending = stream.try_clone().expect("clone");
        let sender = std::thread::spawn(move || {
            let sent = sending.write_all(&bytes);
            // The listener reads to a newline or the end; the end is this.
            let _ = sending.shutdown(std::net::Shutdown::Write);
            sent
        });
        let mut line = String::new();
        BufReader::new(stream)
            .read_line(&mut line)
            .expect("an answer");
        let _ = sender.join().expect("the sender");
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("{line:?}: {e}"))
    }

    /// Over the real socket: a bad token, a wrong action, malformed JSON, a
    /// line too long, a line never ended and a notice too long each quit
    /// nothing and leave one refused audit line. Then the one good request
    /// quits, so a listener that quit on nothing could not pass either.
    #[test]
    fn every_bad_request_over_the_real_socket_quits_nothing_and_is_recorded() {
        let dir = tempfile::Builder::new()
            .prefix("un")
            .tempdir()
            .expect("tempdir");
        let quit = Recorded::default();
        listen(dir.path(), Duration::from_secs(5), quit.clone()).expect("listening");
        let token = std::fs::read_to_string(dir.path().join(TOKEN_FILE)).expect("the token");
        let good = |notice_ms: u64| {
            serde_json::json!({
                "action": UPDATE_NOW,
                "token": token,
                "requester": "socket test",
                "notice_ms": notice_ms,
            })
            .to_string()
        };
        let line = |s: String| format!("{s}\n").into_bytes();
        let bad: [(&str, Vec<u8>); 6] = [
            (
                "a bad token",
                line(good(50).replace(&token, &"f".repeat(64))),
            ),
            (
                "a wrong action",
                line(good(50).replace(UPDATE_NOW, "quit_now")),
            ),
            ("malformed JSON", line(good(50).replacen('}', "", 1))),
            (
                "a line too long",
                line(format!("{}{}", good(50), " ".repeat(LINE_MAX as usize))),
            ),
            ("a line never ended", good(50).into_bytes()),
            ("a notice too long", line(good(NOTICE_MAX_MS + 1))),
        ];
        for (what, bytes) in bad {
            let reply = ask(dir.path(), bytes);
            assert!(!reply.ok && reply.pid.is_none(), "{what}: {reply:?}");
            assert!(reply.error.is_some(), "{what}: no reason given");
        }
        assert_eq!(quit.seen(), Vec::<String>::new(), "a bad request quit");
        let lines = audit(dir.path());
        let outcomes: Vec<&str> = lines
            .iter()
            .map(|l| l["outcome"].as_str().expect("an outcome"))
            .collect();
        assert_eq!(outcomes, ["refused"; 6], "{lines:#?}");
        assert!(
            lines.iter().all(|l| l["peer"]["pid"] == std::process::id()),
            "each refusal names its asker: {lines:#?}"
        );

        let reply = ask(dir.path(), line(good(50)));
        assert!(reply.ok, "{reply:?}");
        assert_eq!(reply.pid, Some(std::process::id()));
        assert_eq!(quit.seen(), ["announce socket test", "exit"]);
        let outcomes: Vec<String> = audit(dir.path())
            .iter()
            .skip(6)
            .map(|l| l["outcome"].as_str().expect("an outcome").to_owned())
            .collect();
        assert_eq!(outcomes, ["accepted", "quitting"]);
    }

    /// The kernel names the asker: this process, by its uid, pid and program.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_asker_is_named_by_the_kernel() {
        let (a, _b) = UnixStream::pair().expect("a pair");
        let named = peer(&a).expect("the peer");
        assert_eq!(named.uid, me().uid);
        assert_eq!(named.pid, Some(std::process::id()));
        let exe = std::env::current_exe().expect("exe");
        assert_eq!(
            named
                .exe
                .map(PathBuf::from)
                .map(|p| p.canonicalize().expect("canon")),
            Some(exe.canonicalize().expect("canon"))
        );
    }
}
