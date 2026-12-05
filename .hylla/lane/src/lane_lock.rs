//! The lane lock: one lane command at a time changes a lane's index or files. Each command that
//! does (a sync's merge, `commit`, `cut --slot`, `release`, `free`) takes an exclusive
//! whole-file advisory lock (an open-file-description lock on macOS) on [`LOCK_FILE`] in the lane's own git folder, never among its files, and holds it until
//! it ends. Two runs of `lane land` that end together each sync every lane; without the lock one
//! sync's failure path could abort the other's merge half-way and leave the lane's index and files
//! behind its new head. A second command in the same lane waits a bounded time, then gives up and
//! names the holder. The lock ends with its process, so a crash leaves only the file, which the
//! next command simply takes.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{Seek as _, SeekFrom, Write as _};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use camino::Utf8Path;

use crate::git::Git;
use crate::{Error, Result};

/// The lock file, in the lane's git folder (`git rev-parse --absolute-git-dir`).
pub const LOCK_FILE: &str = "lane.lock";

/// How long a second command waits for a lane: a sync's checks and merge take seconds, and a
/// commit runs git's hooks too, so 60 s covers both with room, while a land's sync over every lane
/// still ends within minutes when one lane stays held.
pub const WAIT_LIMIT: Duration = Duration::from_secs(60);

/// The pause between two tries. Under [`crate::machine::TEST_POLL_VAR`] the pause is that step,
/// and the wait still counts [`WAIT_LIMIT`] in pauses of this size, so a test takes no time.
pub const WAIT_PAUSE: Duration = Duration::from_secs(2);

/// Tries in all: one at once, then one after each pause until the limit.
pub const WAIT_TRIES: u32 = (WAIT_LIMIT.as_secs() / WAIT_PAUSE.as_secs()) as u32 + 1;

/// What the lock file says about its holder: one line, `<command> pid <pid> since <UTC time>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Holder {
    pub command: String,
    pub pid: u32,
    pub since: String,
}

impl Holder {
    /// This process, running `command`, from now.
    pub fn me(command: &str) -> Self {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        Self {
            command: command.to_owned(),
            pid: std::process::id(),
            since: crate::log::rfc3339(secs),
        }
    }

    /// The file's line.
    pub fn line(&self) -> String {
        format!("{} pid {} since {}\n", self.command, self.pid, self.since)
    }

    /// The holder a lock file's text names, or `None` when it is not one such line.
    pub fn parse(text: &str) -> Option<Self> {
        let line = text.lines().next()?.trim();
        let (command, rest) = line.split_once(" pid ")?;
        let (pid, since) = rest.split_once(" since ")?;
        let command = command.trim();
        let since = since.trim();
        if command.is_empty() || since.is_empty() || since.contains(char::is_whitespace) {
            return None;
        }
        Some(Self {
            command: command.to_owned(),
            pid: pid.trim().parse().ok()?,
            since: since.to_owned(),
        })
    }
}

/// The holder as the waiting line and the refusal name it, read from the lock file's `text`.
pub fn describe(text: &str) -> String {
    match Holder::parse(text) {
        Some(h) => format!("lane {}, pid {}, since {}", h.command, h.pid, h.since),
        None if text.trim().is_empty() => "its holder has not written its name yet".to_owned(),
        None => {
            let shown: String = text.trim().chars().take(80).collect();
            format!("its lock file reads {shown:?}")
        }
    }
}

/// A held lane, released when this drops.
#[derive(Debug)]
pub struct LaneHold {
    file: File,
    line: String,
    current: std::cell::Cell<bool>,
}

impl LaneHold {
    /// Authorize exactly this invocation. A later folder needs uninterrupted custody:
    /// any other lane command overwrites the request or its consumption receipt.
    /// Return the worker result separately from the receipt check so a worker error is not lost.
    pub fn handoff<T>(
        &self,
        main: &str,
        args: &[&str],
        run: impl FnOnce([u8; 32]) -> T,
    ) -> std::io::Result<(T, std::io::Result<()>)> {
        use std::io::{Error, Read as _};
        if !self.current.get() {
            return Err(Error::other("cleanup lane changed hands"));
        }
        let mut id = [0; 32];
        File::open("/dev/urandom")?.read_exact(&mut id)?;
        let issued = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(Error::other)?
            .as_secs();
        // Only the digest goes into the lock file. Waiters can read that file.
        let mut hash = std::process::Command::new("git")
            .current_dir(main)
            .args(["hash-object", "--stdin"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()?;
        hash.stdin
            .take()
            .ok_or_else(|| Error::other("no hash input"))?
            .write_all(&id)?;
        let output = hash.wait_with_output()?;
        if !output.status.success() {
            return Err(Error::other("cannot hash cleanup request"));
        }
        let digest = std::str::from_utf8(&output.stdout)
            .map_err(Error::other)?
            .trim();
        if !matches!(digest.len(), 40 | 64) || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::other("invalid cleanup digest"));
        }
        let record = serde_json::to_string(&(digest, issued, main, args))?;
        let pending = format!("{}{record}", self.line);
        let receipt = format!("{}used {digest}", self.line);
        let mut file = &self.file;
        file.set_len(0)?;
        file.rewind()?;
        file.write_all(pending.as_bytes())?;
        self.current.set(false);
        file.unlock()?;
        let result = run(id);
        let received = (|| {
            // An active worker keeps the lock even when cargo or the caller has ended.
            file.try_lock().map_err(Error::other)?;
            file.rewind()?;
            let mut state = String::new();
            (&mut file).take(65537).read_to_string(&mut state)?;
            if state != receipt && state != pending {
                return Err(Error::other("cleanup lane changed hands"));
            }
            // Revoke an unconsumed request before a late worker can use it.
            file.set_len(0)?;
            file.rewind()?;
            file.write_all(self.line.as_bytes())?;
            self.current.set(true);
            if state == receipt {
                Ok(())
            } else {
                Err(Error::other("cleanup worker did not consume its request"))
            }
        })();
        Ok((result, received))
    }
}

/// A lane another command still held when the wait ran out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub holder: String,
}

impl std::fmt::Display for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "another lane command holds this lane ({}); still held after {} s",
            self.holder,
            WAIT_LIMIT.as_secs()
        )
    }
}

/// Holds the lane at `lane`, whose git runs through `git`, for `command`, waiting as
/// [`hold_at`] does on the real clock, or on the test step. `Ok(Err)` is a lane still held when
/// the wait ran out.
pub fn hold_lane(
    git: &Git,
    lane: &Utf8Path,
    command: &str,
) -> Result<std::result::Result<LaneHold, Held>> {
    let path = git.git_dir()?.join(LOCK_FILE);
    let pause = crate::machine::test_step().unwrap_or(WAIT_PAUSE);
    hold_at(
        path.as_std_path(),
        lane,
        &Holder::me(command),
        WAIT_TRIES,
        || std::thread::sleep(pause),
        |line| println!("{line}"),
    )
    .map_err(|source| Error::Io {
        what: format!("lock {path}"),
        source,
    })
}

/// [`hold_lane`] for a command that fails when the wait runs out: the failure names the lane and
/// the holder.
pub fn hold_or_fail(git: &Git, lane: &Utf8Path, command: &str) -> Result<LaneHold> {
    hold_lane(git, lane, command)?.map_err(|held| Error::Failed(format!("{lane}: {held}")))
}

/// Takes the exclusive lock on the file at `path`, made when missing and never truncated before
/// the lock is held, then writes `me` into it. While another holds it: one line through `say`,
/// `<lane>: another lane command holds this lane (<holder>); waiting`, then a `pause` before each
/// new try, at most `tries` tries. A file whose lock nobody holds is simply taken, whatever it
/// says.
pub fn hold_at(
    path: &Path,
    lane: &Utf8Path,
    me: &Holder,
    tries: u32,
    mut pause: impl FnMut(),
    mut say: impl FnMut(&str),
) -> std::io::Result<std::result::Result<LaneHold, Held>> {
    let mut options = OpenOptions::new();
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let mut file = options
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    let mut tried = 1;
    let mut said = false;
    loop {
        match file.try_lock() {
            Ok(()) => {
                file.set_len(0)?;
                file.seek(SeekFrom::Start(0))?;
                file.write_all(me.line().as_bytes())?;
                return Ok(Ok(LaneHold {
                    file,
                    line: me.line(),
                    current: true.into(),
                }));
            }
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(e)) => return Err(e),
        }
        let holder = describe(&std::fs::read_to_string(path).unwrap_or_default());
        if !said {
            say(&format!(
                "{lane}: another lane command holds this lane ({holder}); waiting"
            ));
            said = true;
        }
        if tried >= tries {
            return Ok(Err(Held { holder }));
        }
        tried += 1;
        pause();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn holder(command: &str, pid: u32, since: &str) -> Holder {
        Holder {
            command: command.into(),
            pid,
            since: since.into(),
        }
    }

    #[test]
    fn the_lock_line_reads_back_and_anything_else_is_no_holder() {
        let sync = holder("sync", 4242, "2026-12-02T07:09:25Z");
        assert_eq!(sync.line(), "sync pid 4242 since 2026-12-02T07:09:25Z\n");
        assert_eq!(Holder::parse(&sync.line()), Some(sync.clone()));
        // (case, text, holder)
        let cases = [
            (
                "no newline",
                "commit pid 7 since 2026-01-01T00:00:00Z",
                Some(holder("commit", 7, "2026-01-01T00:00:00Z")),
            ),
            (
                "a command of two words",
                "commit --conclude-merge pid 7 since 2026-01-01T00:00:00Z\n",
                Some(holder("commit --conclude-merge", 7, "2026-01-01T00:00:00Z")),
            ),
            ("empty", "", None),
            ("no pid", "sync since 2026-01-01T00:00:00Z", None),
            (
                "a pid that is no number",
                "sync pid x since 2026-01-01T00:00:00Z",
                None,
            ),
            ("no time", "sync pid 7 since ", None),
            ("no command", " pid 7 since 2026-01-01T00:00:00Z", None),
            ("a time of two words", "sync pid 7 since a b", None),
        ];
        for (case, text, want) in cases {
            assert_eq!(Holder::parse(text), want, "{case}");
        }
    }

    #[test]
    fn the_holder_is_named_from_its_line_or_from_what_the_file_says() {
        assert_eq!(
            describe("sync pid 4242 since 2026-12-02T07:09:25Z\n"),
            "lane sync, pid 4242, since 2026-12-02T07:09:25Z"
        );
        assert_eq!(describe(" \n"), "its holder has not written its name yet");
        assert_eq!(describe("junk"), "its lock file reads \"junk\"");
        assert_eq!(
            Held {
                holder: "lane sync, pid 1, since x".into()
            }
            .to_string(),
            "another lane command holds this lane (lane sync, pid 1, since x); still held after 60 s"
        );
        assert_eq!(
            WAIT_TRIES, 31,
            "one try at once, then one after each 2 s pause for 60 s"
        );
    }

    #[test]
    fn a_free_file_is_taken_and_written_and_a_held_one_waits_then_names_its_holder() {
        let tmp = tempfile::tempdir().expect("tmp");
        let lane = Utf8Path::new("/lanes/wt-a");
        let me = holder("sync", 1, "2026-12-02T00:00:00Z");
        // A left-over file whose lock nobody holds.
        let free = tmp.path().join("free.lock");
        std::fs::write(
            &free,
            "commit pid 99 since 2026-01-01T00:00:00Z\nlonger old text\n",
        )
        .expect("old");
        let hold = hold_at(
            &free,
            lane,
            &me,
            3,
            || panic!("no pause"),
            |_| panic!("no line"),
        )
        .expect("io")
        .expect("free");
        assert_eq!(std::fs::read_to_string(&free).expect("read"), me.line());
        drop(hold);

        let missing = tmp.path().join("missing.lock");
        let made = hold_at(
            &missing,
            lane,
            &me,
            1,
            || panic!("no pause"),
            |_| panic!("no line"),
        );
        assert!(matches!(made, Ok(Ok(_))), "a missing file is made");

        // Its own file: a child another test forks keeps a copy of a held descriptor until it
        // starts its program, so a lock just dropped can still read as held.
        let held = tmp.path().join("held.lock");
        std::fs::write(&held, "commit pid 99 since 2026-01-01T00:00:00Z\n").expect("held");
        let other = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&held)
            .expect("open");
        other.try_lock().expect("the test holds it");
        let paused = std::cell::Cell::new(0);
        let mut said = Vec::new();
        let got = hold_at(
            &held,
            lane,
            &me,
            4,
            || paused.set(paused.get() + 1),
            |line| said.push(line.to_owned()),
        )
        .expect("io");
        let holder = "lane commit, pid 99, since 2026-01-01T00:00:00Z".to_owned();
        assert_eq!(got.err(), Some(Held { holder }));
        assert_eq!(paused.get(), 3, "a pause before each new try");
        assert_eq!(
            said,
            [
                "/lanes/wt-a: another lane command holds this lane (lane commit, pid 99, since 2026-01-01T00:00:00Z); waiting"
            ],
            "one line, however long the wait"
        );
        assert_eq!(
            std::fs::read_to_string(&held).expect("read"),
            "commit pid 99 since 2026-01-01T00:00:00Z\n",
            "a waiter never writes"
        );
        drop(other);
    }
}
