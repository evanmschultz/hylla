//! The builders' turns beside the gate: one heavy run per slot, each slot one lock folder.
//!
//! Each slot is a folder named in [`LOCK_DIRS`], with the file [`HOLDER_FILE`] inside, in the
//! folder the checkout's local, untracked [`ROOT_FILE`] declares with its one key [`ROOT_KEY`].
//! A run takes the first free slot in that order. The place is
//! declared, never inferred: nothing else is read for it, not the build folder, not
//! `.hylla/cargo-build.toml`, not `CARGO_TARGET_DIR`. The tool refuses, and runs nothing, when
//! that file is missing, unreadable or unparsable, has any other key, or its value is not an
//! absolute path to an existing folder with no `..` part. Every run prints the lock paths it uses.
//! A hand-made lock with those names excludes this tool and the other way round. Creating the
//! folder is the atomic step: it fails when the folder exists. The holder line is written to a
//! temporary file in the new folder and renamed into place, so a holder file is never a part line.
//!
//! Two checkouts whose files name different folders do not exclude each other. That is a wrong
//! machine setting, which the printed lock path shows; the tool cannot detect it alone.
//!
//! The ownership promise is cooperative. It holds among participants that never remove or
//! replace a lock they do not hold. Under that assumption the tool removes only its own lock, or a
//! lock whose work is proven ended: it removes a lock only while its holder file still reads the
//! line this run wrote, or the line it judged ended. It is no guarantee against a process that
//! rewrites a held lock between that read and the removal.
//!
//! The holder line names the wrapper (this process) and its start time, and, once it started, the
//! program with its start time and process group ([`HolderLine`]). The program runs in a process
//! group of its own. So a wrapper that is stopped, by a kill or a closed terminal, leaves the
//! program running, and the slot stays held until the program's work ends. The program's stdin
//! is empty: a background group that reads the terminal is stopped, and its wrapper would wait
//! for ever.
//!
//! Before a run reports a slot held, it judges the hold. The work is proven ended only
//! when the wrapper is gone or its pid has another start time, the program's process group has no
//! member, and the program's pid is gone or has another start time. Then the run frees the slot by
//! the exact line it read. A reused wrapper pid has another start time, so it reads as
//! gone. A reused group id has a member, so the slot stays held: the safe side. Anything not proven
//! stays held: a line in an older format or another tool's, a line whose program was not yet
//! recorded, a start time not read, a process table error, and every system but macOS. No signal
//! is ever sent. A link or a file where a lock folder would be is never followed, and a free
//! touches only the folder that was read.
//!
//! The program's own end does not end the hold while a process it left in its group still runs,
//! or while its group cannot be read: the wrapper keeps the slot then, and a later run frees it
//! once the work is proven ended. A system with no reader at all releases on the program's own
//! end.
//!
//! The proof sees only the program's process group. Work that leaves it is not seen: a process
//! that makes a group or session of its own, such as a test runner's test processes or a daemon,
//! and anything launchd starts for the run, such as a simulator or an app opened with `open`.
//! Such work can outlive a freed slot.
//!
//! Each hold found with no work, freed or in an older format with its process gone, gets one
//! `held-idle` line on stderr and in [`AUDIT_FILE`] in the lock root, which the tool keeps under
//! [`AUDIT_LIMIT`].
//!
//! A wait has an end. A slot can stand in a state no run ends by itself: a hold a person must
//! free, a hold the tool cannot judge, a run service's line whose service is gone, a folder with
//! no holder file, or a link or a file where the folder would be. When every slot has stood so,
//! unchanged, for [`STUCK_LIMIT`], `--wait` gives up with [`STUCK`] and names each way out. A
//! hold proven live keeps the wait going: its work ends by itself, or a person ends it. A hold
//! the tool cannot judge because a start time is missing ends the wait after its hour even
//! while its work still runs.
//!
//! A slot's clock starts at its holder file's modified time when the process its line names is
//! gone or it names none: a hold a person must free, and a line that names no process. A run
//! service's line whose service is gone is timed from the wait's first sight of it, since its
//! run may still build. Every other stuck slot is timed from the wait's first sight of it too, as
//! [`Doubt::file_time_counts`] says for each hold the tool cannot judge: the file's age says when
//! the line was written, not when its work stopped. So are a slot this wait saw in use, an ended
//! hold that could not be freed, a folder with no holder file, a lock that is not a folder, and a
//! file time later than now.

use std::collections::HashSet;
use std::collections::hash_map::RandomState;
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::hash::BuildHasher;
use std::io::{self, ErrorKind, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};

mod proc_table;

pub(crate) use proc_table::{ProcTable, RealProcTable};

/// The slots' lock folder names in the declared root, tried in this order; hand-made locks use
/// the same names. One more name is one more builder run beside the gate.
pub const LOCK_DIRS: [&str; 2] = ["fable-heavy-1.lock", "fable-heavy-2.lock"];

/// The local, untracked file, relative to the workspace root, that declares the lock's root.
pub const ROOT_FILE: &str = ".hylla/heavy-run.toml";

/// The one key [`ROOT_FILE`] holds: the absolute folder the lock folder is made in.
const ROOT_KEY: &str = "lock_root";

/// What a refusal tells the reader to write into [`ROOT_FILE`].
const ROOT_EXAMPLE: &str = r#"lock_root = "/Volumes/HyllaBuild""#;

/// The file inside the lock folder that names its holder.
pub const HOLDER_FILE: &str = "holder";

/// The file a take writes the holder line to before renaming it to [`HOLDER_FILE`].
pub const HOLDER_TEMP: &str = "holder.part";

/// The file in the lock root that records each hold found with no work.
pub const AUDIT_FILE: &str = "heavy-run-held-idle.log";

/// The size limit of [`AUDIT_FILE`] in bytes. A line that would pass it first cuts the file to
/// its newest lines, up to half the limit.
const AUDIT_LIMIT: u64 = 256 * 1024;

/// What a holder line writes for a start time the process table could not read.
const UNKNOWN: &str = "unknown";

/// How long `--wait` sleeps between two tries.
const POLL: Duration = Duration::from_secs(1);

/// The exit code of a run refused because another holder has the lock (sysexits' `EX_TEMPFAIL`,
/// "try again later"), so a caller can tell it from the program's own failure.
pub const REFUSED: i32 = 75;

/// The exit code of a wait that gave up because every slot stood held, past [`STUCK_LIMIT`], by
/// a hold no run ends by itself (sysexits' `EX_UNAVAILABLE`). It is not [`REFUSED`]: trying
/// again later does not help until a person frees a slot. The run service's client uses 69 for
/// the same kind of state: what would end the wait is not there.
pub const STUCK: i32 = 69;

/// How long every slot must stand held, unchanged, by a hold no run ends by itself before
/// `--wait` gives up with [`STUCK`]. One hour, the run service's default `waiting_limit_secs`
/// for the same kind of lock: long enough for a person who saw the held-idle line to free a slot,
/// short enough that a forgotten lock stops every session's heavy runs for an hour, not for ever.
/// A live hold whose work never ends is not counted: a person ends a live process. It is a
/// constant: [`ROOT_FILE`] declares only the lock's place, and the run service reads that file
/// too, so a second key there would change what three readers accept. The service's default
/// `waiting_limit_secs` names this constant, so the two cannot drift apart.
pub const STUCK_LIMIT: Duration = Duration::from_secs(3_600);

pub const USAGE: &str =
    "usage: cargo xtask heavy-run --holder <name> [--wait] -- <program> [args...]
       cargo xtask heavy-run --status";

const HELP: &str = "\
Runs one heavy command under a builders' turn lock beside the gate.

The command inherits only the run service's operator names plus PATH, CASCADE_SCRATCH_ROOT
and CARGO_TARGET_DIR. To pass another name, use -- env NAME=value <cmd>.

There are two slots, the folders fable-heavy-1.lock and fable-heavy-2.lock, each with the file
holder inside, in the folder that this checkout's local, untracked file .hylla/heavy-run.toml
declares. A run takes the first free slot in that order. That file holds one key:
  lock_root = \"/Volumes/HyllaBuild\"
Nothing else is read for the place: not the build folder, not .hylla/cargo-build.toml, not
CARGO_TARGET_DIR. A lock made by hand with those names counts the same.

The tool refuses, and runs nothing (--status too), when the file is missing, cannot be read or
parsed, or has any key besides lock_root (so a misspelt key is not silently ignored), or when
lock_root is missing, empty, relative, contains `..`, or is not an existing folder. A relative
path is refused, never resolved. Every run, and --status, prints the lock paths on stderr before
it takes or reads a lock.

Two checkouts whose files name different folders do not exclude each other. That is a wrong
setting on this machine, which the printed lock paths show; the tool cannot detect it alone.

  --holder <name>  who takes the turn; holder gets one line: the name, this process id and
                   start time and a unique token, then the program's process id, start time
                   and process group once it started
  --wait           wait for a free slot instead of refusing; each slot's holder is printed once;
                   gives up with exit code 69 when every slot has stood an hour held by a
                   hold no run ends by itself (see below)
  --status         print whether each slot is held and by whom; exits 0 and changes nothing

Without --wait, two held slots refuse the run with exit code 75 and print each holder. The
program inherits stdout, stderr and the environment. Its stdin is empty: a program under
heavy-run cannot read the terminal or a pipe. The exit code is the program's own; a program
killed by a signal gives 128 plus the signal number. So 69 and 75 can also be the program's own
codes: stderr tells them apart, since a wait that gave up ends with the line \"gave up the wait
with exit code 69\" and a refusal prints \"refused:\" lines, and in both nothing ran.

The program runs in a process group of its own, so Ctrl-C at a terminal stops this wrapper
and not the program. If this wrapper is stopped (Ctrl-C, a kill, a closed terminal), the
program goes on and its slot stays held until it ends; --status shows it.

The slot this run took is released when the program ends, fails or cannot start, and only
while its holder still reads the line this run wrote. When the program ends but a process it
left in its group still runs, or its group cannot be read, the slot stays held, and a later run
frees it once the work is proven ended. A system with no process table reader releases on the
program's own end, with a warning. Otherwise nothing is removed and a
warning names what holder reads. If the program started but its end could not be observed,
the lock is kept and the error names the process id.

Before a run reports a slot held, it checks the hold. When the wrapper that took it is gone
(or its process id now has another start time), the program's process group has no member,
and the program's process id is gone (or has another start time), the work ended: the run
frees the slot, only while holder still reads the line it checked, and takes it. A reused
process group id has a member, so that slot stays held. Anything not proven stays held: a
line in an older format or another tool's, a line whose program was not yet recorded, a
process table that cannot be read, and every system but macOS. No signal is ever sent.
A line in the run service's shape, <holder> run=r<N> pid=<pid> token=<token>, with or without
svc=<8 lowercase hex digits> after run=r<N>, is never freed here and never read as idle: its run
may still build after the service's process is gone, so only the service's console frees it.
--status shows the same verdict for each slot and frees nothing. A link or a file where a lock
folder would be is never followed: that slot reads as held, and a person must check it.

A wait has an end. When every slot has stood for one hour (3600 seconds), unchanged, in a
state no run ends by itself, --wait gives up with exit code 69, runs nothing and prints each
slot, its line, how long it has stood and the way out. Such a state is a hold a person must
free, a hold that stays held because the tool cannot judge it, a run service's line whose
service process is gone, a folder with no holder file, a link or a file where the folder would
be, or an ended hold that could not be freed. The way out is to free the slot by hand: remove
<lock>/holder (and holder.part or a holder.freeing- file if one is there), then the folder; for
a run service's line, free-lock <folder name> attest at the service's console.

A slot's hour counts from its holder file's modified time, or from the wait's first sight of it
if that is earlier, when the process its line names is gone or it names none: a hold a person
must free, and a line that names no process. A run service's line whose service process is gone
counts from the wait's first sight of it, since its run may still build. Every other slot's hour
counts from the wait's first sight of it alone, since the file's age says when the line was
written, not when its work stopped: a slot this wait saw in use (from the first look that
finds it in one of these states), a process table that could not be read, an ended hold that could
not be freed, a line with no start time for its wrapper, a wrapper gone before it recorded
its program, a program that runs with no recorded start time, a line whose process group is
not its program's, a folder with no holder file or with one that cannot be read, a link or a
file where the folder would be, and a holder file whose modified time is later than now. Any error
from the process table counts so, whatever its cause: a table that stays unreadable ends the
wait after its hour, even when the work behind the slot still runs. So does a line with no start
time for its wrapper, or a running program with no recorded start time: such a slot ends the
wait after its hour even while its work still runs. A changed line or a new folder starts that
slot's hour again. While any slot is proven in use the wait goes on: a live hold whose work
never ends is for a person to end.

The check sees only the program's process group. Work that leaves it is not seen: a process
that makes a group of its own (a test runner's tests, a daemon), and anything launchd starts
for the run (a simulator, an app opened with open). Such work can outlive a freed slot.

Each hold found with no work gets one held-idle line on stderr and in the file
heavy-run-held-idle.log in the lock folder's root, with the slot, the holder, since (the
holder file's modified time) and the reason. A hold in an older format or another tool's
(not the run service's), whose process is gone, is recorded once per wait or refusal, and a
person must free it:
remove <lock>/holder, then the folder. A take stopped between writing its line and renaming it
leaves <lock>/holder.part, and a free stopped midway leaves <lock>/holder.freeing-<token>: remove
that file too before the folder. At a run service's console, free-lock <folder name> attest
frees such a lock on the operator's word after its own checks. A hold whose wrapper never
recorded its program stays held unrecorded: the program may still run. The file is kept under
256 KiB.

Ownership is cooperative. Among participants that never remove or replace a lock they do not
hold, this tool removes only its own lock or a lock whose work is proven ended. It is no
guarantee against a process that rewrites a held lock.";

/// What the command line asks for.
#[derive(Debug, PartialEq, Eq)]
enum Cmd {
    Help,
    Status,
    Run {
        holder: String,
        wait: bool,
        command: Vec<String>,
    },
}

/// `cargo xtask heavy-run ...`: the exit code the process ends with.
pub fn run(root: &Path, args: &[String]) -> Result<i32> {
    match parse_args(args)? {
        Cmd::Help => {
            println!("{USAGE}\n\n{HELP}");
            Ok(0)
        }
        Cmd::Status => {
            let dirs = lock_dirs(root)?;
            print_lock_paths(&dirs);
            println!("{}", statuses(&dirs, &RealProcTable));
            Ok(0)
        }
        Cmd::Run {
            holder,
            wait,
            command,
        } => {
            let dirs = lock_dirs(root)?;
            print_lock_paths(&dirs);
            let mut sleep = || std::thread::sleep(POLL);
            let pause: &mut dyn FnMut() = &mut sleep;
            let pause = wait.then_some(pause);
            let outcome = heavy_run(&dirs, &holder, pause, &command, &RealProcTable)?;
            Ok(code_of(&outcome))
        }
    }
}

fn parse_args(args: &[String]) -> Result<Cmd> {
    let (flags, command) = match args.iter().position(|a| a == "--") {
        Some(at) => (&args[..at], Some(&args[at + 1..])),
        None => (args, None),
    };
    let (mut holder, mut wait, mut status) = (None, false, false);
    let mut it = flags.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--help" | "-h" => return Ok(Cmd::Help),
            "--status" => status = true,
            "--wait" => wait = true,
            "--holder" => match it.next() {
                Some(name) if valid_name(name) && !name.contains(" run=r") => {
                    holder = Some(name.clone())
                }
                _ => bail!(
                    "--holder needs a name: one line, not empty, not starting with `-`, without \
                     ` run=r` (the run service's mark)\n{USAGE}"
                ),
            },
            other => bail!("unknown argument {other}\n{USAGE}"),
        }
    }
    if status {
        if holder.is_some() || wait || command.is_some() {
            bail!("--status takes nothing else\n{USAGE}");
        }
        return Ok(Cmd::Status);
    }
    let Some(holder) = holder else {
        bail!("--holder <name> is needed\n{USAGE}");
    };
    let command = match command {
        Some(c) if !c.is_empty() => c.to_vec(),
        _ => bail!("a program is needed after `--`\n{USAGE}"),
    };
    Ok(Cmd::Run {
        holder,
        wait,
        command,
    })
}

/// A name fits in the holder's one line and is never a flag taken by mistake.
pub fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && !name.starts_with('-') && !name.contains(['\n', '\r'])
}

/// The slots' lock folders for the checkout at `root`: each of [`LOCK_DIRS`] in the root its
/// [`ROOT_FILE`] declares, in order. Nothing else is read for the place.
pub fn lock_dirs(root: &Path) -> Result<Vec<PathBuf>> {
    let lock_root = lock_root_in(&root.join(ROOT_FILE)).map_err(anyhow::Error::msg)?;
    Ok(LOCK_DIRS.iter().map(|name| lock_root.join(name)).collect())
}

fn print_lock_paths(dirs: &[PathBuf]) {
    for dir in dirs {
        eprintln!("heavy-run: lock {}", dir.display());
    }
}

/// The lock root `file` declares, once it is checked to be an existing folder. Every refusal
/// names `file`, says what is wrong and what to write.
pub fn lock_root_in(file: &Path) -> Result<PathBuf, String> {
    let refuse = |why: String| {
        format!(
            "heavy-run refuses and runs nothing: {} {why}. Write {ROOT_EXAMPLE} into {ROOT_FILE}, \
             naming the folder that holds the lock",
            file.display()
        )
    };
    let text = match fs::read_to_string(file) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Err(refuse("is missing".into())),
        Err(e) => return Err(refuse(format!("cannot be read ({e})"))),
    };
    let lock_root = lock_root_from(&text).map_err(refuse)?;
    match fs::metadata(&lock_root) {
        Ok(meta) if meta.is_dir() => Ok(lock_root),
        Ok(_) => Err(refuse(format!(
            "names {}, which is not a folder",
            lock_root.display()
        ))),
        Err(e) if e.kind() == ErrorKind::NotFound => Err(refuse(format!(
            "names {}, which does not exist",
            lock_root.display()
        ))),
        Err(e) => Err(refuse(format!(
            "names {}, which cannot be read ({e})",
            lock_root.display()
        ))),
    }
}

/// The lock root the text of [`ROOT_FILE`] declares, with the checks that need no disk: the
/// text is TOML with the one key [`ROOT_KEY`] and no other, and its value is a non-empty
/// absolute path with no `..` part. A relative path is refused, never resolved: two runs started
/// from different folders would read it as two places.
fn lock_root_from(text: &str) -> Result<PathBuf, String> {
    let table = text
        .parse::<toml::Table>()
        .map_err(|e| format!("cannot be parsed as TOML ({})", e.to_string().trim_end()))?;
    if let Some(other) = table.keys().find(|k| *k != ROOT_KEY) {
        return Err(format!(
            "has the unknown key `{other}`; it may hold only `{ROOT_KEY}`"
        ));
    }
    let value = match table.get(ROOT_KEY) {
        None => return Err(format!("has no `{ROOT_KEY}` key")),
        Some(toml::Value::String(value)) => value,
        Some(_) => return Err(format!("has a `{ROOT_KEY}` that is not a string")),
    };
    if value.is_empty() {
        return Err(format!("has an empty `{ROOT_KEY}`"));
    }
    let path = PathBuf::from(value);
    if !path.is_absolute() {
        return Err(format!(
            "has `{ROOT_KEY}` {value:?}, which is not an absolute path"
        ));
    }
    if path.components().any(|c| c == Component::ParentDir) {
        return Err(format!("has `{ROOT_KEY}` {value:?}, which contains `..`"));
    }
    Ok(path)
}

/// How a run under the lock ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The program ran (with the lock held) and ended with `code`.
    Ran { code: i32, release: Release },
    /// Other holders had every slot and no wait was asked: nothing ran. One holder per slot,
    /// in slot order.
    Refused { holders: Vec<String> },
    /// A wait gave up: every slot stood held, past its limit, by a hold no run ends by itself.
    /// Nothing ran. One line per slot, in slot order, naming the folder, its holder, how long it
    /// stood and the way out.
    Stuck { lines: Vec<String> },
}

/// What releasing the lock did.
#[derive(Debug, PartialEq, Eq)]
pub enum Release {
    /// The holder file still read this run's line: file and folder are gone.
    Released,
    /// The holder file reads something else: nothing was removed.
    NotOurs(String),
    /// No holder file (or no folder) was there: nothing was removed.
    NoHolder,
    /// A read or a removal failed; the text names it.
    Failed(String),
    /// The program ended but these processes of its group still run: nothing was removed, and a
    /// later run frees the slot once the group is empty.
    StillRunning(Vec<u32>),
    /// The program ended but its group could not be read, so its work is not proven ended:
    /// nothing was removed. The text is the read's error.
    Unread(String),
}

impl Release {
    /// The warning to print for a lock left in place, or `None` once it is released.
    pub fn warning(&self, dir: &Path) -> Option<String> {
        let dir = dir.display();
        match self {
            Release::Released => None,
            Release::NotOurs(found) => Some(format!(
                "heavy-run: warning: left {dir} in place: its holder file reads {:?}, not the \
                 line this run wrote",
                found.trim_end()
            )),
            Release::NoHolder => Some(format!(
                "heavy-run: warning: left {dir} alone: it has no holder file, so it is not this \
                 run's"
            )),
            Release::Failed(why) => Some(format!(
                "heavy-run: warning: could not release {dir}: {why}"
            )),
            Release::Unread(why) => Some(format!(
                "heavy-run: {dir} stays held: the program ended, but its process group could not be \
                 read ({why}); a later run frees it once its work is proven ended"
            )),
            Release::StillRunning(pids) => Some(format!(
                "heavy-run: {dir} stays held: the program ended, but processes {pids:?} of its group \
                 still run; a later run frees it once they end"
            )),
        }
    }
}

/// The held lock. Dropping it releases it, so a panic before the program starts still frees the
/// turn; [`Lock::release`] does the same and says what happened; [`Lock::keep`] disarms it. Once
/// the program started, the run disarms the guard, so a panic keeps the slot while the program
/// may still run.
#[must_use = "the lock is released when the guard drops"]
#[derive(Debug)]
pub struct Lock {
    dir: PathBuf,
    /// The holder line as last written; a release compares the holder file against it.
    line: String,
    /// What [`Lock::line()`] says when it is a wrapper's line; a lock [`try_take`] made has none.
    holder: Option<HolderLine>,
    /// Set once the guard has nothing left to do on drop: released, or kept on purpose.
    done: bool,
}

impl Lock {
    /// The exact line this lock's holder file was written with, so a caller that keeps the lock
    /// can later free it by that line.
    pub fn line(&self) -> &str {
        &self.line
    }

    /// Rewrites the holder file to name the started `program`, only while the file still reads
    /// this lock's line. A temporary file renamed over it means no reader sees half a line. That
    /// file has a token in its name, not [`HOLDER_TEMP`]: this folder is not new, so a fixed name
    /// could meet a file a killed run left there. A lock whose line names no wrapper has no program
    /// to record.
    fn record(&mut self, program: Program) -> Result<(), String> {
        let Some(mut holder) = self.holder.clone() else {
            return Err("its holder line names no wrapper, so it records no program".to_owned());
        };
        holder.program = Some(program);
        let line = holder.to_string();
        let path = self.dir.join(HOLDER_FILE);
        match fs::read(&path) {
            Ok(found) if found == self.line.as_bytes() => {}
            Ok(_) => {
                return Err(format!(
                    "{} no longer reads this run's line",
                    path.display()
                ));
            }
            Err(e) => return Err(format!("reading {}: {e}", path.display())),
        }
        let tmp = self.dir.join(format!("{HOLDER_FILE}.tmp-{:016x}", token()));
        if let Err(e) = fs::write(&tmp, &line).and_then(|()| fs::rename(&tmp, &path)) {
            let _ = fs::remove_file(&tmp);
            return Err(format!("writing {}: {e}", path.display()));
        }
        self.line = line;
        self.holder = Some(holder);
        Ok(())
    }

    /// Removes the holder file and the folder, only when the file still reads this lock's line.
    pub fn release(mut self) -> Release {
        self.done = true;
        release(&self.dir, &self.line)
    }

    /// Leaves the lock in place and disarms the guard, so dropping it removes nothing.
    /// Returns the lock folder.
    pub fn keep(mut self) -> PathBuf {
        self.done = true;
        std::mem::take(&mut self.dir)
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        if !self.done
            && let Some(w) = release(&self.dir, &self.line).warning(&self.dir)
        {
            eprintln!("{w}");
        }
    }
}

pub fn release(dir: &Path, line: &str) -> Release {
    release_with(dir, line, sync_dir)
}

/// [`release`] with the folder sync `sync`, so a test can make the sync fail.
fn release_with(dir: &Path, line: &str, sync: fn(&Path) -> io::Result<()>) -> Release {
    let holder = dir.join(HOLDER_FILE);
    match fs::read_to_string(&holder) {
        Ok(found) if found == line => {}
        Ok(found) => return Release::NotOurs(found),
        Err(e) if e.kind() == ErrorKind::NotFound => return Release::NoHolder,
        Err(e) => return Release::Failed(format!("reading {}: {e}", holder.display())),
    }
    if let Err(e) = fs::remove_file(&holder) {
        return Release::Failed(format!("removing {}: {e}", holder.display()));
    }
    if let Err(e) = fs::remove_dir(dir) {
        return Release::Failed(format!("removing {}: {e}", dir.display()));
    }
    sync_root_after_removal(dir, sync);
    Release::Released
}

/// Syncs the lock root once the lock folder `dir` is removed. The slot is free either way, so a
/// failed sync is only a warning: a crash may bring the folder back, and a person clears it then.
pub(crate) fn sync_root_after_removal(dir: &Path, sync: fn(&Path) -> io::Result<()>) {
    let root = lock_root_of(dir);
    if let Err(e) = sync(root) {
        eprintln!(
            "heavy-run: {} was removed, but syncing {} failed, so the removal may not survive a \
             crash: {e}",
            dir.display(),
            root.display()
        );
    }
}

/// A token no other run writes: a hash of a per-process count under std's `RandomState`, whose
/// keys the operating system's randomness seeds. It needs no clock.
fn token() -> u64 {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    RandomState::new().hash_one(COUNT.fetch_add(1, Ordering::Relaxed))
}

/// The file operations a take and its cleanup use. A test gives its own, so a failed write, a
/// failed rename or a failed cleanup needs no broken disk.
#[derive(Debug, Clone, Copy)]
pub struct LockOps {
    pub create_dir: fn(&Path) -> io::Result<()>,
    /// Writes the whole text to a new file and syncs that file, so a rename publishes it whole.
    pub write: fn(&Path, &[u8]) -> io::Result<()>,
    pub rename: fn(&Path, &Path) -> io::Result<()>,
    pub remove_file: fn(&Path) -> io::Result<()>,
    pub remove_dir: fn(&Path) -> io::Result<()>,
    /// Syncs a folder, so the names made or removed in it survive a crash. A take syncs the lock
    /// folder once its holder file is in place, then the lock root. A crash before the root's
    /// sync can still leave the folder standing without its holder file; a person clears that.
    pub sync_dir: fn(&Path) -> io::Result<()>,
}

impl LockOps {
    /// The real file system.
    pub const SYSTEM: Self = Self {
        create_dir,
        write: write_synced,
        rename,
        remove_file,
        remove_dir,
        sync_dir,
    };
}

fn create_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir(dir)
}

fn rename(from: &Path, to: &Path) -> io::Result<()> {
    fs::rename(from, to)
}

fn remove_file(path: &Path) -> io::Result<()> {
    fs::remove_file(path)
}

fn remove_dir(dir: &Path) -> io::Result<()> {
    fs::remove_dir(dir)
}

pub(crate) fn sync_dir(dir: &Path) -> io::Result<()> {
    fs::File::open(dir)?.sync_all()
}

/// The folder that holds the lock folder `dir`, which a take or a release syncs.
fn lock_root_of(dir: &Path) -> &Path {
    match dir.parent() {
        Some(root) if !root.as_os_str().is_empty() => root,
        _ => Path::new("."),
    }
}

/// Writes `text` to a new file at `path` and syncs it, so a rename of it never shows a short file.
fn write_synced(path: &Path, text: &[u8]) -> io::Result<()> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(text)?;
    file.sync_all()
}

/// What one try at one slot came to, judged from that try's own folder creation and writes. Its
/// texts name files by their names in the lock folder, never by path, so the queue may show them.
#[derive(Debug)]
pub enum TakeOutcome {
    /// The folder was made and its holder file reads this take's full line.
    Taken(Lock),
    /// The folder exists: another holder has the slot. Nothing was touched.
    Busy,
    /// Creating the folder failed for another reason than that it exists, so nothing was made.
    FailedBeforeCreate(io::Error),
    /// The folder was made, putting the holder file in place failed, and the cleanup removed the
    /// folder again: nothing of this take stands. The text names the failure.
    Undone(String),
    /// The folder was made, putting the holder file in place failed, and the cleanup failed too,
    /// so a folder of this take may still stand at `slot`, with a partial temporary file or even
    /// a holder file in it. Only a person or a recorded proof may free it.
    Uncertain { slot: PathBuf, why: String },
}

/// Tries to take the lock at `dir` for `name` with the line the run service writes for its own
/// slots: `<name> pid=<this process> token=<token>`. Heavy-run reads that line as another tool's:
/// held while its process runs and never freed by proof, so only the service frees it, by that
/// exact line.
pub fn try_take(dir: &Path, name: &str, ops: &LockOps) -> TakeOutcome {
    let line = format!("{name} pid={} token={:016x}\n", std::process::id(), token());
    put(dir, line, None, ops)
}

/// Makes the lock folder at `dir` and puts `line` in it, which `holder` says when it is a
/// wrapper's line. The line goes to [`HOLDER_TEMP`] inside the new folder and is renamed to
/// [`HOLDER_FILE`], so the holder file is the full line or absent, never part of it. Then the lock
/// folder is synced, and the lock root after it, so a taken lock survives a crash whole. A failed
/// write is cleaned up by removing only what this take made: its temporary file, then the folder,
/// which a remove refuses while anything else is inside, so a holder file there is never removed.
/// A failed sync keeps the take, with a warning: the lock is whole and excludes others, and
/// undoing it could leave a folder with no holder file, which holds the slot until a person acts.
fn put(dir: &Path, line: String, holder: Option<HolderLine>, ops: &LockOps) -> TakeOutcome {
    match (ops.create_dir)(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::AlreadyExists => return TakeOutcome::Busy,
        Err(e) => return TakeOutcome::FailedBeforeCreate(e),
    }
    let temp = dir.join(HOLDER_TEMP);
    let path = dir.join(HOLDER_FILE);
    let placed = (ops.write)(&temp, line.as_bytes())
        .map_err(|e| format!("writing the holder line to {HOLDER_TEMP}: {e}"))
        .and_then(|()| {
            (ops.rename)(&temp, &path)
                .map_err(|e| format!("renaming {HOLDER_TEMP} to {HOLDER_FILE}: {e}"))
        });
    let why = match placed {
        Ok(()) => {
            if let Err(why) = synced(dir, ops) {
                eprintln!(
                    "heavy-run: {} is taken, but {why}, so the take may not survive a crash",
                    dir.display()
                );
            }
            return TakeOutcome::Taken(Lock {
                dir: dir.to_path_buf(),
                line,
                holder,
                done: false,
            });
        }
        Err(why) => why,
    };
    let cleanup = match (ops.remove_file)(&temp) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("removing {HOLDER_TEMP}: {e}")),
    }
    .and_then(|()| (ops.remove_dir)(dir).map_err(|e| format!("removing the lock folder: {e}")));
    match cleanup {
        Ok(()) => TakeOutcome::Undone(why),
        Err(left) => TakeOutcome::Uncertain {
            slot: dir.to_path_buf(),
            why: format!("{why}; the cleanup failed ({left}), so the lock may still stand"),
        },
    }
}

/// Syncs the lock folder `dir`, which holds its holder file now, then the lock root, so once the
/// root is synced the folder it names already holds a synced holder file.
fn synced(dir: &Path, ops: &LockOps) -> Result<(), String> {
    (ops.sync_dir)(dir).map_err(|e| format!("syncing the lock folder: {e}"))?;
    (ops.sync_dir)(lock_root_of(dir)).map_err(|e| format!("syncing the lock root: {e}"))
}

/// The outcome of the first slot of `dirs`, in order, that is not [`TakeOutcome::Busy`], or
/// `Busy` when every slot is. A try that failed stops the take, so one take never claims two
/// slots. Each try is [`try_take`]'s atomic folder creation, so two runs never take one slot.
pub fn take_first(dirs: &[PathBuf], name: &str, ops: &LockOps) -> TakeOutcome {
    first_try(dirs, name, ops).map_or(TakeOutcome::Busy, |(_, outcome)| outcome)
}

/// The first slot of `dirs` whose try is not [`TakeOutcome::Busy`], with that outcome; `None`
/// when every slot is busy.
fn first_try<'a>(
    dirs: &'a [PathBuf],
    name: &str,
    ops: &LockOps,
) -> Option<(&'a Path, TakeOutcome)> {
    dirs.iter().find_map(|dir| match try_take(dir, name, ops) {
        TakeOutcome::Busy => None,
        other => Some((dir.as_path(), other)),
    })
}

/// [`TakeOutcome`] as heavy-run's command line reports it: the lock, `None` when held, or an
/// error that names what failed and whether a lock was left in place.
fn lock_of(dir: &Path, outcome: TakeOutcome) -> Result<Option<Lock>> {
    match outcome {
        TakeOutcome::Taken(lock) => Ok(Some(lock)),
        TakeOutcome::Busy => Ok(None),
        TakeOutcome::FailedBeforeCreate(e) => {
            Err(e).with_context(|| format!("creating the lock {}", dir.display()))
        }
        TakeOutcome::Undone(why) => bail!("{why}; the lock {} was removed again", dir.display()),
        TakeOutcome::Uncertain { slot, why } => {
            bail!("{why}; the lock {} was left in place", slot.display())
        }
    }
}

/// Takes the lock at `dir` for `name`, or `None` when the folder already exists. The holder line
/// names this process, started at `wrapper_start`, and no program yet. It goes in through
/// [`HOLDER_TEMP`] renamed into place, so no reader sees part of it.
pub(crate) fn take(dir: &Path, name: &str, wrapper_start: Option<u64>) -> Result<Option<Lock>> {
    let holder = HolderLine {
        name: name.to_owned(),
        wrapper: std::process::id(),
        wrapper_start,
        token: token(),
        program: None,
    };
    let line = holder.to_string();
    lock_of(dir, put(dir, line, Some(holder), &LockOps::SYSTEM))
}

/// A holder line in this tool's format: who holds the slot, the wrapper process that took it,
/// and, once it started, the program the wrapper runs.
///
/// Before the program starts: `<name> pid=<pid> start=<start> token=<token> program=none`.
/// After: `<name> pid=<pid> start=<start> token=<token> program=<pid> program-start=<start>
/// pgid=<pgid>`, one line. Each start is the process's start time in microseconds since
/// the epoch, or `unknown` when the process table could not read it; the token is 16 lowercase
/// hex digits. The fields are read from the right, so a name may hold spaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HolderLine {
    pub(crate) name: String,
    pub(crate) wrapper: u32,
    pub(crate) wrapper_start: Option<u64>,
    pub(crate) token: u64,
    pub(crate) program: Option<Program>,
}

/// The program a wrapper started: its pid, start time and process group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Program {
    pub(crate) pid: u32,
    pub(crate) start: Option<u64>,
    pub(crate) pgid: u32,
}

impl fmt::Display for HolderLine {
    /// The line with its newline, as the holder file holds it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let start = |s: Option<u64>| s.map_or_else(|| UNKNOWN.to_owned(), |s| s.to_string());
        write!(
            f,
            "{} pid={} start={} token={:016x}",
            self.name,
            self.wrapper,
            start(self.wrapper_start),
            self.token
        )?;
        match self.program {
            None => writeln!(f, " program=none"),
            Some(p) => writeln!(
                f,
                " program={} program-start={} pgid={}",
                p.pid,
                start(p.start),
                p.pgid
            ),
        }
    }
}

impl HolderLine {
    /// The holder line `text` is, when it is exactly one line in this format, newline included.
    pub(crate) fn parse(text: &str) -> Option<HolderLine> {
        let line = text.strip_suffix('\n')?;
        if line.contains(['\n', '\r']) {
            return None;
        }
        let (rest, last) = line.rsplit_once(' ')?;
        let (rest, program) = if last == "program=none" {
            (rest, None)
        } else {
            let pgid = pid_number(last.strip_prefix("pgid=")?)?;
            let (rest, start) = rest.rsplit_once(' ')?;
            let start = start_value(start.strip_prefix("program-start=")?)?;
            let (rest, pid) = rest.rsplit_once(' ')?;
            let pid = pid_number(pid.strip_prefix("program=")?)?;
            (rest, Some(Program { pid, start, pgid }))
        };
        let (rest, token) = rest.rsplit_once(' ')?;
        let token = token.strip_prefix("token=")?;
        if token.len() != 16
            || !token
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return None;
        }
        let token = u64::from_str_radix(token, 16).ok()?;
        let (rest, start) = rest.rsplit_once(' ')?;
        let wrapper_start = start_value(start.strip_prefix("start=")?)?;
        let (name, pid) = rest.rsplit_once(' ')?;
        let wrapper = pid_number(pid.strip_prefix("pid=")?)?;
        valid_name(name).then(|| HolderLine {
            name: name.to_owned(),
            wrapper,
            wrapper_start,
            token,
            program,
        })
    }
}

/// A pid as a line writes it: decimal digits only, above 0.
fn pid_number(text: &str) -> Option<u32> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok().filter(|pid| *pid > 0)
}

/// A start time as a line writes it: decimal digits, or [`UNKNOWN`] for `Some(None)`.
fn start_value(text: &str) -> Option<Option<u64>> {
    if text == UNKNOWN {
        return Some(None);
    }
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok().map(Some)
}

/// The pid a line in any other format names: its last `pid=<digits>` word. This tool's older
/// lines, other tools' lines and the run service's lines
/// (`<holder> run=r<N> [svc=<id>] pid=<pid> token=<token>`) all name one.
pub(crate) fn old_format_pid(text: &str) -> Option<u32> {
    text.split_whitespace()
        .rev()
        .find_map(|word| word.strip_prefix("pid=").and_then(pid_number))
}

/// What a slot reads as when a link or a file stands where its lock folder would. Nothing in
/// it or behind it is read or changed.
const NOT_A_FOLDER: &str =
    "it is not a folder of its own (a link or a file stands there); a person must check it";

/// Why a lock folder with no holder file stays held, and what a person does about it. A take
/// stopped before its rename leaves [`HOLDER_TEMP`] in the folder, and a free stopped midway
/// leaves the holder file it moved aside.
const NO_HOLDER: &str = "it has no holder file; a person must check that its work ended, then \
     remove holder.part or a holder.freeing- file if one is there, then the folder; a run \
     service's console frees it on the operator's word with free-lock <folder name> attest";

/// What a status adds after the holder of a hold proven ended.
const ENDED_NOTE: &str =
    " (ended: its wrapper is gone and its program's process group is empty; the next run frees it)";

/// Whether the work a hold guards may still run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// The wrapper, or a member of the program's group, still runs: the hold is in use.
    Live,
    /// Proof that the work ended: the slot may be freed.
    Ended,
    /// The hold's process is gone, but the end of its work cannot be proven: a person must free
    /// it. The text says why.
    Idle(String),
    /// The tool cannot tell, so the hold stays. The text says why.
    Unsure(String),
    /// A line in the run service's shape whose process, the given pid, is gone. Its run's
    /// process group may still build, so only the service's console frees it. Only the exact
    /// shapes [`QueueName`] reads count; any other ` run=r` line is another tool's.
    Service(u32),
}

impl Verdict {
    /// What a status or a held line adds after the holder; nothing for a hold in use.
    fn note(&self) -> String {
        match self {
            Verdict::Live => String::new(),
            Verdict::Ended => ENDED_NOTE.to_owned(),
            Verdict::Idle(why) => format!(" (idle: {why}; a person must free it)"),
            Verdict::Unsure(why) => format!(" (unsure: {why}; it stays held)"),
            Verdict::Service(pid) => format!(
                " (held by the run service: its process {pid} is gone, but its run may still \
                 build; the service's console frees it)"
            ),
        }
    }
}

/// How the reason for a failed process-table read starts.
const TABLE_UNREAD: &str = "the process table could not be read";

/// Why the tool cannot tell whether the work a hold guards still runs. A judgement keeps the
/// reason typed, so a wait can choose the clock it times the hold by.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Doubt {
    /// The line names no process.
    NoProcess,
    /// A read of the process table failed with this error.
    TableUnread(String),
    /// The line names its wrapper's pid with no start time, so whether the wrapper lives is not
    /// read: a reused pid would read as live.
    NoWrapperStart(u32),
    /// The wrapper with this pid is gone and never recorded its program.
    NoProgram(u32),
    /// The line names process group `pgid`, which is not the group of its program `pid`.
    OtherGroup { pgid: u32, pid: u32 },
    /// The program with this pid runs, and its start time was not recorded.
    NoProgramStart(u32),
    /// The lock folder has no holder file.
    NoHolderFile,
    /// The holder file cannot be read.
    UnreadableHolder,
}

impl Doubt {
    /// The reason as a verdict and a status show it.
    fn why(&self) -> String {
        match self {
            Doubt::NoProcess => "its holder line names no process".to_owned(),
            Doubt::TableUnread(e) => format!("{TABLE_UNREAD}: {e}"),
            Doubt::NoWrapperStart(pid) => {
                format!("the start time of its wrapper, process {pid}, was not recorded")
            }
            Doubt::NoProgram(pid) => format!(
                "its wrapper, process {pid}, is gone and never recorded its program, which may \
                 still run; a person must check that its work ended before freeing it"
            ),
            Doubt::OtherGroup { pgid, pid } => format!(
                "its line names process group {pgid}, which is not the group of its program, \
                 process {pid}"
            ),
            Doubt::NoProgramStart(pid) => {
                format!("process {pid} runs, and its program's start time was not recorded")
            }
            Doubt::NoHolderFile => NO_HOLDER.to_owned(),
            Doubt::UnreadableHolder => "its holder file cannot be read".to_owned(),
        }
    }

    /// Whether a wait may start the hold's clock at its holder file's modified time. Only a line
    /// that names no process may: nothing of it can still run. Every other reason leaves work
    /// that may still run or a read that may pass, so the file's age says nothing of when the
    /// work stopped, and the clock starts when the wait first sees the hold. A table error counts
    /// so whatever its cause; the wait's limit bounds one that lasts.
    fn file_time_counts(&self) -> bool {
        matches!(self, Doubt::NoProcess)
    }

    /// The verdict this reason gives.
    fn verdict(self) -> Verdict {
        Verdict::Unsure(self.why())
    }
}

/// Judges the holder line `text` against the process table. Only `Verdict::Ended` lets a run
/// free the slot, and only when a line in this tool's format proves it: the wrapper is gone or
/// its pid has another start time, the program's process group has no member, and the
/// program's pid is gone or has another start time. Every other case keeps the hold.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn judge(text: &str, table: &dyn ProcTable) -> Verdict {
    judged(text, table).unwrap_or_else(Doubt::verdict)
}

/// `judge` with the reason of an unsure verdict kept typed.
fn judged(text: &str, table: &dyn ProcTable) -> Result<Verdict, Doubt> {
    let Some(line) = HolderLine::parse(text) else {
        let pid = old_format_pid(text).ok_or(Doubt::NoProcess)?;
        return Ok(match table.start_time(pid).map_err(Doubt::TableUnread)? {
            Some(_) => Verdict::Live,
            None if queue_line(text)
                .and_then(QueueName::parse)
                .is_some_and(|name| name.run.is_some()) =>
            {
                Verdict::Service(pid)
            }
            None => Verdict::Idle(format!(
                "its process {pid} is gone, but its line is not in this tool's current format, \
                 so the end of its work cannot be proven"
            )),
        });
    };
    let recorded = line
        .wrapper_start
        .ok_or(Doubt::NoWrapperStart(line.wrapper))?;
    if table.start_time(line.wrapper).map_err(Doubt::TableUnread)? == Some(recorded) {
        return Ok(Verdict::Live);
    }
    let program = line.program.ok_or(Doubt::NoProgram(line.wrapper))?;
    if program.pgid != program.pid {
        return Err(Doubt::OtherGroup {
            pgid: program.pgid,
            pid: program.pid,
        });
    }
    if !table
        .group_members(program.pgid)
        .map_err(Doubt::TableUnread)?
        .is_empty()
    {
        return Ok(Verdict::Live);
    }
    match (
        table.start_time(program.pid).map_err(Doubt::TableUnread)?,
        program.start,
    ) {
        (None, _) => Ok(Verdict::Ended),
        (Some(now), Some(then)) if now != then => Ok(Verdict::Ended),
        (Some(_), Some(_)) => Ok(Verdict::Live),
        (Some(_), None) => Err(Doubt::NoProgramStart(program.pid)),
    }
}

/// One read of a slot.
enum Slot {
    Free,
    Held(Seen),
    /// The lock folder could not be read; the text names why.
    Unknown(String),
}

/// A held slot as one read found it.
struct Seen {
    /// The holder as a person reads it.
    holder: String,
    /// The holder file's exact text, when it could be read.
    text: Option<String>,
    /// The holder file's modified time.
    since: Option<SystemTime>,
    /// Whether a wait may start this hold's clock at `since`: false when work of its line may
    /// still run or its reading may pass, so the file's age says nothing of when the work
    /// stopped. Only a hold no run ends by itself uses it.
    file_clock: bool,
    /// Which folder was read, so a free touches only that one.
    folder: Option<FolderId>,
    verdict: Verdict,
}

/// A folder's device and file number: the same folder for as long as it stands.
pub(crate) type FolderId = (u64, u64);

/// The identity of the lock folder at `dir`, or `None` when `dir` is not a folder of its own (a
/// link or a file stands there), cannot be read, or the system gives no identity.
pub(crate) fn folder_id(dir: &Path) -> Option<FolderId> {
    let meta = fs::symlink_metadata(dir)
        .ok()
        .filter(fs::Metadata::is_dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some((meta.dev(), meta.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        None
    }
}

/// Reads the slot at `dir` and judges its hold. It reads only.
fn see(dir: &Path, table: &dyn ProcTable) -> Slot {
    match fs::symlink_metadata(dir) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Slot::Unknown(NOT_A_FOLDER.to_owned()),
        Err(e) if e.kind() == ErrorKind::NotFound => return Slot::Free,
        Err(e) => return Slot::Unknown(e.to_string()),
    }
    let folder = folder_id(dir);
    let path = dir.join(HOLDER_FILE);
    let since = fs::metadata(&path).and_then(|m| m.modified()).ok();
    let (holder, text, found) = match fs::read_to_string(&path) {
        Ok(text) => {
            let shown = if text.trim().is_empty() {
                "an empty holder file".to_owned()
            } else {
                text.trim().to_owned()
            };
            let found = judged(&text, table);
            (shown, Some(text), found)
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {
            ("no holder file".to_owned(), None, Err(Doubt::NoHolderFile))
        }
        Err(e) => (
            format!("an unreadable holder file ({e})"),
            None,
            Err(Doubt::UnreadableHolder),
        ),
    };
    // A run service's run may still build after its service is gone, so its file's age says
    // nothing of when the work stopped.
    let file_clock = match &found {
        Ok(Verdict::Service(_)) => false,
        Ok(_) => true,
        Err(doubt) => doubt.file_time_counts(),
    };
    Slot::Held(Seen {
        holder,
        text,
        since,
        file_clock,
        folder,
        verdict: found.unwrap_or_else(Doubt::verdict),
    })
}

/// One line on whether the lock at `dir` is held, by whom, and, for a hold not plainly in use,
/// its verdict. It reads only and frees nothing.
pub(crate) fn status(dir: &Path, table: &dyn ProcTable) -> String {
    match see(dir, table) {
        Slot::Free => format!("free: {}", dir.display()),
        Slot::Held(seen) => format!(
            "held: {} by {}{}",
            dir.display(),
            seen.holder,
            seen.verdict.note()
        ),
        Slot::Unknown(e) => format!("unknown: {}: {e}", dir.display()),
    }
}

/// One [`status`] line per slot, in slot order. It reads only.
pub(crate) fn statuses(dirs: &[PathBuf], table: &dyn ProcTable) -> String {
    dirs.iter()
        .map(|dir| status(dir, table))
        .collect::<Vec<_>>()
        .join("\n")
}

/// What freeing an ended hold did.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Freed {
    /// The holder file still read the line judged ended: file and folder are gone.
    Removed,
    /// The holder file read something else, or was gone: nothing was removed.
    Changed,
    /// A step failed; the text names it.
    Failed(String),
}

/// Frees the slot at `dir` only while it is still the folder `folder` that was read, a folder of
/// its own and no link, and its holder file reads exactly `expected`.
///
/// A holder file that already reads something else is left alone. Otherwise it is renamed
/// aside, which only one process can do, and its bytes are compared again, so no run can replace
/// them between the comparison and the removal. While the file is aside the folder still stands,
/// so no run can take the slot. A file that reads anything else goes back, never over a holder
/// file written meanwhile, and the folder stays. A folder that holds anything more keeps its
/// holder file and stays, so its evidence is never lost.
pub(crate) fn free(dir: &Path, expected: &str, folder: FolderId) -> Freed {
    if folder_id(dir) != Some(folder) {
        return Freed::Changed;
    }
    let holder = dir.join(HOLDER_FILE);
    match fs::read(&holder) {
        Ok(found) if found == expected.as_bytes() => {}
        Ok(_) => return Freed::Changed,
        Err(e) if e.kind() == ErrorKind::NotFound => return Freed::Changed,
        Err(e) => return Freed::Failed(format!("reading {}: {e}", holder.display())),
    }
    let aside = dir.join(format!("{HOLDER_FILE}.freeing-{:016x}", token()));
    match fs::rename(&holder, &aside) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => return Freed::Changed,
        // Another free removed the folder between the read and the rename. The system then
        // answers with an error that is not "not found", so ask the folder itself.
        Err(_) if folder_id(dir) != Some(folder) => return Freed::Changed,
        Err(e) => return Freed::Failed(format!("moving {} aside: {e}", holder.display())),
    }
    match fs::read(&aside) {
        Ok(found) if found == expected.as_bytes() => {}
        _ => return put_back(&aside, &holder),
    }
    let kept = |why: String| match put_back(&aside, &holder) {
        Freed::Changed => Freed::Failed(why),
        failed => failed,
    };
    if folder_id(dir) != Some(folder) {
        return kept(format!(
            "{} is no longer the folder that was read",
            dir.display()
        ));
    }
    match others(dir, &aside) {
        Ok(others) if others.is_empty() => {}
        Ok(others) => {
            return kept(format!(
                "{} also holds {}; a person must check and remove them, then the next run \
                 frees it",
                dir.display(),
                others.join(", ")
            ));
        }
        Err(e) => return kept(format!("listing {}: {e}", dir.display())),
    }
    if let Err(e) = fs::remove_file(&aside) {
        return Freed::Failed(format!("removing {}: {e}", aside.display()));
    }
    match fs::remove_dir(dir) {
        Ok(()) => {
            sync_root_after_removal(dir, sync_dir);
            Freed::Removed
        }
        Err(e) => {
            let why = format!("removing {}: {e}", dir.display());
            Freed::Failed(write_back(&holder, expected, why))
        }
    }
}

/// The names in `dir` other than `aside`, in order.
fn others(dir: &Path, aside: &Path) -> std::io::Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path != aside {
            let name = path.file_name().unwrap_or_default();
            names.push(name.to_string_lossy().into_owned());
        }
    }
    names.sort();
    Ok(names)
}

/// Writes `line` back as the holder file after a free stopped halfway, so the slot keeps its
/// evidence, and returns `why` with what happened. `create_new` never replaces a holder file
/// written meanwhile.
fn write_back(holder: &Path, line: &str, why: String) -> String {
    let put = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(holder)
        .and_then(|mut file| file.write_all(line.as_bytes()));
    match put {
        Ok(()) => format!("{why}; {} was written back", holder.display()),
        Err(e) => format!("{why}; writing {} back failed: {e}", holder.display()),
    }
}

/// Puts a holder file moved aside back in place. A hard link never replaces a holder file its
/// owner wrote meanwhile; that newer file is kept and the one aside is dropped.
fn put_back(aside: &Path, holder: &Path) -> Freed {
    match fs::hard_link(aside, holder) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
        Err(e) => {
            return Freed::Failed(format!(
                "putting {} back: {e}; it is still at {}",
                holder.display(),
                aside.display()
            ));
        }
    }
    match fs::remove_file(aside) {
        Ok(()) => Freed::Changed,
        Err(e) => Freed::Failed(format!("removing {}: {e}", aside.display())),
    }
}

/// The most bytes of a holder that a held-idle line quotes, so one long holder file cannot take
/// the audit file past its limit.
const QUOTED: usize = 1024;

/// The held-idle line for the hold `seen` at `dir`, with its newline. `since` is the
/// holder file's modified time in seconds since the epoch. The holder is cut to [`QUOTED`].
fn held_idle(dir: &Path, seen: &Seen, reason: &str) -> String {
    let slot = dir.file_name().map_or_else(
        || dir.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let since = unix_secs(seen.since);
    let holder = cut(&seen.holder, QUOTED);
    format!("held-idle slot={slot} holder={holder:?} since={since} reason={reason:?}\n")
}

/// The longest start of `text` that is at most `max` bytes and ends on a character boundary.
fn cut(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// `time` in whole seconds since the epoch, or [`UNKNOWN`].
fn unix_secs(time: Option<SystemTime>) -> String {
    match time.and_then(|t| t.duration_since(UNIX_EPOCH).ok()) {
        Some(since) => since.as_secs().to_string(),
        None => UNKNOWN.to_owned(),
    }
}

/// Prints the held-idle `line` on stderr and appends it to [`AUDIT_FILE`] beside `dir`.
fn record_idle(dir: &Path, line: &str) {
    eprint!("heavy-run: {line}");
    let path = dir.with_file_name(AUDIT_FILE);
    if let Err(e) = append_audit(&path, line, AUDIT_LIMIT) {
        eprintln!(
            "heavy-run: warning: could not record the line in {}: {e}",
            path.display()
        );
    }
}

/// Appends `line` to the audit file at `path`. When the file would pass `limit` bytes, it is
/// first cut to its newest whole lines, up to half the limit, through a temporary file and a
/// rename. Two runs that cut it at once can lose a line of each other's; stderr still shows it.
fn append_audit(path: &Path, line: &str, limit: u64) -> std::io::Result<()> {
    let size = match fs::metadata(path) {
        Ok(meta) => meta.len(),
        Err(e) if e.kind() == ErrorKind::NotFound => 0,
        Err(e) => return Err(e),
    };
    let adds = u64::try_from(line.len()).unwrap_or(u64::MAX);
    if size.saturating_add(adds) > limit {
        let text = fs::read(path)?;
        let keep = usize::try_from(limit / 2).unwrap_or(usize::MAX);
        let cut = text.len().saturating_sub(keep);
        let from = if cut == 0 || text[cut - 1] == b'\n' {
            cut
        } else {
            text[cut..]
                .iter()
                .position(|b| *b == b'\n')
                .map_or(text.len(), |at| cut + at + 1)
        };
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(format!(".tmp-{:016x}", token()));
        let tmp = PathBuf::from(tmp);
        if let Err(e) = fs::write(&tmp, &text[from..]).and_then(|()| fs::rename(&tmp, path)) {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
    }
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(line.as_bytes())
}

/// A held slot as one look reports it.
struct HeldSlot {
    /// The holder as a person reads it.
    holder: String,
    /// What a status adds after the holder.
    note: String,
    /// Set when no run ends this hold by itself.
    stuck: Option<Stuck>,
}

/// A hold no run ends by itself, with what a wait needs to time it.
struct Stuck {
    /// What the slot is; a change of it starts the slot's clock again.
    key: StandKey,
    /// The holder file's modified time, when the wait may start the slot's clock there; `None`
    /// times the slot from the wait's first sight of it.
    since: Option<SystemTime>,
    /// How a person ends the hold.
    way_out: String,
}

/// The lock folder's identity, its holder file's exact text and the holder as shown.
type StandKey = (Option<FolderId>, Option<String>, String);

impl Stuck {
    /// A held slot `seen` that no run ends by itself, freed by `way_out`. Its clock starts at the
    /// holder file's time only when [`Seen::file_clock`] allows it, else when the wait first
    /// sees it.
    fn of(seen: &Seen, way_out: String) -> Self {
        Self {
            key: (seen.folder, seen.text.clone(), seen.holder.clone()),
            since: seen.since.filter(|_| seen.file_clock),
            way_out,
        }
    }
}

/// How a person ends the hold `seen` at `dir` when no run ends it, or `None` when its work may
/// still end by itself or the next try frees it.
fn way_out(dir: &Path, seen: &Seen) -> Option<String> {
    let holder = dir.join(HOLDER_FILE);
    match &seen.verdict {
        Verdict::Live => None,
        Verdict::Ended if seen.folder.is_some() && seen.text.is_some() => None,
        Verdict::Ended => Some(format!(
            "a person must free it: check that its work ended, then remove {}, then the folder",
            holder.display()
        )),
        Verdict::Idle(_) => Some(format!(
            "a person must free it: remove {}, then the folder",
            holder.display()
        )),
        Verdict::Service(_) => Some(format!(
            "at the run service's console: free-lock {} attest",
            folder_name(dir)
        )),
        Verdict::Unsure(_) if seen.text.is_none() => Some(format!(
            "a person must free it: check that its work ended, then remove {} if it is there, \
             {HOLDER_TEMP} or a {HOLDER_FILE}.freeing- file if one is there, then the folder; \
             or at a run service's console: free-lock {} attest",
            holder.display(),
            folder_name(dir)
        )),
        Verdict::Unsure(_) => Some(format!(
            "a person must free it: check that its work ended, then remove {}, then the folder",
            holder.display()
        )),
    }
}

/// The lock folder's own name, as the run service's console takes it.
fn folder_name(dir: &Path) -> String {
    dir.file_name().map_or_else(
        || dir.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// One look at every slot before a run reports them held. An ended hold is freed by the line
/// read and recorded. A hold a person must free is recorded once per key in `recorded`, which
/// lives for one wait or one refusal. Returns each held slot in slot order, or `None` when a
/// slot was freed or found free, so the caller tries to take one at once.
fn inspect(
    dirs: &[PathBuf],
    table: &dyn ProcTable,
    recorded: &mut HashSet<(PathBuf, String)>,
) -> Option<Vec<HeldSlot>> {
    let mut held = Vec::new();
    let mut again = false;
    for dir in dirs {
        let seen = match see(dir, table) {
            Slot::Free => {
                again = true;
                continue;
            }
            Slot::Unknown(e) => {
                let holder = format!("an unreadable lock ({e})");
                let stuck = Stuck {
                    key: (None, None, holder.clone()),
                    since: None,
                    way_out: format!("a person must check {}", dir.display()),
                };
                held.push(HeldSlot {
                    holder,
                    note: String::new(),
                    stuck: Some(stuck),
                });
                continue;
            }
            Slot::Held(seen) => seen,
        };
        match (&seen.verdict, &seen.text, seen.folder) {
            (Verdict::Ended, Some(text), Some(folder)) => match free(dir, text, folder) {
                Freed::Removed => {
                    let why = "freed: its wrapper is gone and its program's process group is empty";
                    record_idle(dir, &held_idle(dir, &seen, why));
                    again = true;
                    continue;
                }
                Freed::Changed => {
                    again = true;
                    continue;
                }
                Freed::Failed(why) => {
                    // A failure that lasts, such as other files in the folder, is never undone
                    // by a run, so the wait counts it as a hold no one ends. A failure may also
                    // pass, so it is timed from when the wait first sees it.
                    let stuck = Stuck {
                        since: None,
                        ..Stuck::of(&seen, format!("a person must free it: {why}"))
                    };
                    held.push(HeldSlot {
                        holder: seen.holder,
                        note: format!(" (ended, but not freed: {why})"),
                        stuck: Some(stuck),
                    });
                    continue;
                }
            },
            (Verdict::Idle(why), _, _) if recorded.insert((dir.clone(), seen.holder.clone())) => {
                let why = format!(
                    "held: {why}; a person must free it: remove {}, then the folder",
                    dir.join(HOLDER_FILE).display()
                );
                record_idle(dir, &held_idle(dir, &seen, &why));
            }
            _ => {}
        }
        let stuck = way_out(dir, &seen).map(|way| Stuck::of(&seen, way));
        held.push(HeldSlot {
            note: seen.verdict.note(),
            holder: seen.holder,
            stuck,
        });
    }
    (!again).then_some(held)
}

/// What a wait knows of one slot's clock.
enum Clock {
    /// The wait has not looked at the slot yet.
    Unseen,
    /// The slot was last seen in use, or about to be freed.
    InUse,
    /// The slot stands in a state no run ends by itself.
    Stuck(Stand),
}

/// The clock of one slot a wait has seen stand in a state no run ends by itself.
struct Stand {
    key: StandKey,
    /// When the slot's clock started.
    since: SystemTime,
}

/// What a wait reads the time from, and how long every slot may stand stuck before it gives up.
#[derive(Clone, Copy)]
struct WaitLimit<'a> {
    now: &'a dyn Fn() -> SystemTime,
    limit: Duration,
}

/// Times the held slots `held` of one look at `now` in `stands`, one clock per slot in slot
/// order. A slot first seen stuck starts its clock at `now`, or at the earlier time its
/// [`Stuck::since`] gives, which is set only when [`Seen::file_clock`] allows it; a time later
/// than `now` does not count. A slot this wait saw in use starts at `now` whatever its file's
/// time: that time says when the line was written, not when its work stopped. A slot in use
/// drops its clock, and a changed slot starts it again. Returns the refusal lines once every
/// slot has stood stuck for `limit`, else `None`.
fn stuck_lines(
    dirs: &[PathBuf],
    held: &[HeldSlot],
    stands: &mut [Clock],
    now: SystemTime,
    limit: Duration,
) -> Option<Vec<String>> {
    let mut all_past = !held.is_empty();
    for (slot, stand) in held.iter().zip(stands.iter_mut()) {
        let Some(stuck) = &slot.stuck else {
            *stand = Clock::InUse;
            all_past = false;
            continue;
        };
        let started = match std::mem::replace(stand, Clock::Unseen) {
            Clock::Stuck(kept) if kept.key == stuck.key => kept,
            Clock::InUse => Stand {
                key: stuck.key.clone(),
                since: now,
            },
            Clock::Unseen | Clock::Stuck(_) => Stand {
                key: stuck.key.clone(),
                since: stuck.since.filter(|t| *t <= now).unwrap_or(now),
            },
        };
        all_past &= now.duration_since(started.since).unwrap_or_default() >= limit;
        *stand = Clock::Stuck(started);
    }
    if !all_past {
        return None;
    }
    let lines = dirs
        .iter()
        .zip(held)
        .zip(stands.iter())
        .filter_map(|((dir, slot), stand)| {
            let (Some(stuck), Clock::Stuck(stand)) = (&slot.stuck, stand) else {
                return None;
            };
            let stood = now
                .duration_since(stand.since)
                .unwrap_or_default()
                .as_secs();
            Some(format!(
                "heavy-run: gave up: {} has stood {stood}s held by {}{}, which no run ends by \
                 itself; the way out: {}",
                dir.display(),
                slot.holder,
                slot.note,
                stuck.way_out
            ))
        })
        .collect();
    Some(lines)
}

/// Takes the first free slot of `dirs`, in order, for `name`, or `None` when every slot is held.
/// Each try is [`take`]'s atomic folder creation, so two runs never take the same slot.
fn take_any(dirs: &[PathBuf], name: &str, wrapper_start: Option<u64>) -> Result<Option<Lock>> {
    for dir in dirs {
        if let Some(lock) = take(dir, name, wrapper_start)? {
            return Ok(Some(lock));
        }
    }
    Ok(None)
}

/// Whether `line` is a whole holder line [`try_take`] writes for `name`: the name, ` pid=` and
/// digits, ` token=` and sixteen lowercase hex digits, and the closing newline. A line cut short
/// anywhere, its newline included, is not one, and neither is a name whose holder holds a space.
/// The names compare whole: a line whose name carries a service id is not of the same name
/// without it.
pub fn is_holder_line_of(line: &str, name: &str) -> bool {
    queue_line(line) == Some(name)
}

/// The name a whole [`try_take`] line holds, when `line` is one and its name is a queue holder.
fn queue_line(line: &str) -> Option<&str> {
    let body = line.strip_suffix('\n')?;
    let (rest, token) = body.rsplit_once(" token=")?;
    let (found, pid) = rest.rsplit_once(" pid=")?;
    let hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
    (queue_holder(found)
        && !pid.is_empty()
        && pid.bytes().all(|b| b.is_ascii_digit())
        && token.len() == 16
        && token.bytes().all(hex))
    .then_some(found)
}

/// Whether `name` is a queue holder name, as [`QueueName::parse`] reads it.
fn queue_holder(name: &str) -> bool {
    QueueName::parse(name).is_some()
}

/// A queue holder name in its parts: a holder alone, the run service's `<holder> run=r<N>`, or
/// that with ` svc=<8 lowercase hex digits>` after it, the id of the service that wrote it.
/// The holder is a valid name with no space: a holder that may hold a space could end in
/// ` run=r<N>` and read as another holder's run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueueName<'a> {
    pub holder: &'a str,
    /// The run's number as the name writes it, decimal digits only, when the name is a run's.
    pub run: Option<&'a str>,
    /// The id of the service that wrote the name, when the name carries one.
    pub service: Option<u32>,
}

impl<'a> QueueName<'a> {
    /// The parts of `name`, when it is exactly one of the three shapes: one space before each
    /// key, the keys spelt as here, and nothing after the last value.
    pub fn parse(name: &'a str) -> Option<Self> {
        let (holder, run, service) = match name.split_once(" run=r") {
            None => (name, None, None),
            Some((holder, rest)) => {
                let (run, service) = match rest.split_once(' ') {
                    None => (rest, None),
                    Some((run, svc)) => (run, Some(service_id(svc)?)),
                };
                if run.is_empty() || !run.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                (holder, Some(run), service)
            }
        };
        (valid_name(holder) && !holder.contains(char::is_whitespace)).then_some(Self {
            holder,
            run,
            service,
        })
    }

    /// The run's number, when the name is a run's and the number fits.
    pub fn run_number(&self) -> Option<u64> {
        self.run.and_then(|run| run.parse().ok())
    }
}

/// The id `text` holds when it is exactly `svc=` and 8 lowercase hex digits.
fn service_id(text: &str) -> Option<u32> {
    let hex = text.strip_prefix("svc=")?;
    if hex.len() != 8 || !hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    u32::from_str_radix(hex, 16).ok()
}

/// What the program gets beside its words. The default is what the command line gives it: this
/// process's folder, filtered environment, stdout and stderr.
#[derive(Debug, Default)]
pub struct Setup {
    /// The folder it runs in.
    pub cwd: Option<PathBuf>,
    /// Pairs added to the environment it inherits.
    pub env: Vec<(String, String)>,
    /// Where its stdout and stderr both go, so a caller can read them.
    pub output: Option<io::PipeWriter>,
}

impl Setup {
    /// The command's environment, including explicit settings from check-mine.
    pub fn child_env(
        &self,
        caller: impl IntoIterator<Item = (OsString, OsString)>,
    ) -> impl Iterator<Item = (OsString, OsString)> {
        use crate::heavy_queue::{
            config::RunEnv,
            request::{SCRATCH_ROOT_ENV, TARGET_DIR_ENV, inherits},
        };

        // Unlike the service, the lock wrapper has no configured path or build volume.
        // A tools clone also needs its caller's explicit target, not the lane's.
        caller
            .into_iter()
            .filter(|(key, _)| {
                key.to_str().is_some_and(|name| {
                    inherits(RunEnv::Operator, name)
                        || matches!(name, "PATH" | SCRATCH_ROOT_ENV | TARGET_DIR_ENV)
                })
            })
            .chain(self.env.iter().map(|(k, v)| (k.into(), v.into())))
    }
}

/// The command for `program` in a new process group of its own, whose id is its pid. So the
/// group's members are the run's processes and none of the wrapper's. Its stdin is empty: a
/// background group that reads the terminal is stopped, and its wrapper would wait for ever.
fn own_group(program: &str, args: &[String], setup: Setup) -> io::Result<Command> {
    let mut command = Command::new(program);
    command.args(args).stdin(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    command
        .env_clear()
        .envs(setup.child_env(std::env::vars_os()));
    if let Some(dir) = setup.cwd {
        command.current_dir(dir);
    }
    if let Some(output) = setup.output {
        command.stdout(output.try_clone()?).stderr(output);
    }
    Ok(command)
}

/// Runs `command` (a program and its arguments) while holding one slot of `dirs` for `name`.
///
/// The first free slot in order is taken. When every slot is held, each hold is judged through
/// `table` first, and a hold proven ended is freed and taken. Then the run is refused, or with
/// `wait` calls it between tries until a slot is free and takes whichever frees first; each
/// slot's holder is printed once. The program runs in its own process group, and the holder line
/// names it once it started. Only the slot taken is released, after the program ends or
/// fails to start. When the program started but its end cannot be observed, the slot is kept
/// and the error names the program's process id. A wait gives up as [`Outcome::Stuck`] once
/// every slot has stood [`STUCK_LIMIT`] by the system clock in a state no run ends by itself.
pub(crate) fn heavy_run(
    dirs: &[PathBuf],
    name: &str,
    wait: Option<&mut dyn FnMut()>,
    command: &[String],
    table: &dyn ProcTable,
) -> Result<Outcome> {
    let clock = WaitLimit {
        now: &SystemTime::now,
        limit: STUCK_LIMIT,
    };
    heavy_run_with(dirs, name, wait, clock, command, table, Setup::default())
}

/// Runs `command` for `name` in one slot of `dirs` as `--wait` does, with `setup`: how another
/// xtask command sends one run by this route from its own process. The exit code is the one the
/// command line gives: the program's, or [`STUCK`] when the wait gave up.
pub fn run_waiting(dirs: &[PathBuf], name: &str, command: &[String], setup: Setup) -> Result<i32> {
    let mut sleep = || std::thread::sleep(POLL);
    let clock = WaitLimit {
        now: &SystemTime::now,
        limit: STUCK_LIMIT,
    };
    let outcome = heavy_run_with(
        dirs,
        name,
        Some(&mut sleep),
        clock,
        command,
        &RealProcTable,
        setup,
    )?;
    Ok(code_of(&outcome))
}

/// The command line's exit code for `outcome`.
fn code_of(outcome: &Outcome) -> i32 {
    match outcome {
        Outcome::Ran { code, .. } => *code,
        Outcome::Refused { .. } => REFUSED,
        Outcome::Stuck { .. } => STUCK,
    }
}

/// [`heavy_run`] with the wait's clock and limit in `clock`, so a test passes time without
/// sleeping.
fn heavy_run_with(
    dirs: &[PathBuf],
    name: &str,
    mut wait: Option<&mut dyn FnMut()>,
    clock: WaitLimit<'_>,
    command: &[String],
    table: &dyn ProcTable,
    setup: Setup,
) -> Result<Outcome> {
    let [program, args @ ..] = command else {
        bail!("no program to run\n{USAGE}");
    };
    if dirs.is_empty() {
        bail!("no lock slot to take");
    }
    let wrapper_start = table.start_time(std::process::id()).ok().flatten();
    let mut told = false;
    let mut recorded = HashSet::new();
    let mut stands: Vec<Clock> = dirs.iter().map(|_| Clock::Unseen).collect();
    let mut lock = loop {
        if let Some(lock) = take_any(dirs, name, wrapper_start)? {
            break lock;
        }
        let Some(held) = inspect(dirs, table, &mut recorded) else {
            continue;
        };
        let Some(pause) = wait.as_deref_mut() else {
            for (dir, slot) in dirs.iter().zip(&held) {
                eprintln!(
                    "heavy-run: refused: {} is held by {}{}",
                    dir.display(),
                    slot.holder,
                    slot.note
                );
            }
            let holders = held.into_iter().map(|slot| slot.holder).collect();
            return Ok(Outcome::Refused { holders });
        };
        if !told {
            for (dir, slot) in dirs.iter().zip(&held) {
                eprintln!(
                    "heavy-run: waiting: {} is held by {}{}",
                    dir.display(),
                    slot.holder,
                    slot.note
                );
            }
            told = true;
        }
        if let Some(lines) = stuck_lines(dirs, &held, &mut stands, (clock.now)(), clock.limit) {
            for line in &lines {
                eprintln!("{line}");
            }
            eprintln!(
                "heavy-run: gave up the wait with exit code {STUCK}: every slot has stood {}s or \
                 more in a state no run ends by itself; nothing ran",
                clock.limit.as_secs()
            );
            return Ok(Outcome::Stuck { lines });
        }
        pause();
    };
    let taken = lock.dir.clone();
    let dir = taken.as_path();
    eprintln!(
        "heavy-run: {} taken: {}",
        dir.display(),
        lock.line.trim_end()
    );
    eprintln!(
        "heavy-run: the program runs in its own process group; if this wrapper is stopped, the \
         run goes on and holds the slot until it ends; see it with cargo xtask heavy-run --status"
    );
    let mut child = match own_group(program, args, setup).and_then(|mut c| c.spawn()) {
        Ok(child) => child,
        Err(e) => {
            if let Some(w) = lock.release().warning(dir) {
                eprintln!("{w}");
            }
            return Err(e).with_context(|| format!("could not start `{program}`"));
        }
    };
    // The program may run from here on: a panic must keep the slot, which a later run frees on
    // proof that the work ended. Only the release below, after the wait, removes it.
    lock.done = true;
    let pid = child.id();
    let start = table.start_time(pid).ok().flatten();
    if let Err(why) = lock.record(Program {
        pid,
        start,
        pgid: pid,
    }) {
        eprintln!(
            "heavy-run: warning: could not record the program in {}: {why}; if this wrapper is \
             stopped, a person must free the slot",
            dir.display()
        );
    }
    let status = match child.wait() {
        Ok(status) => status,
        Err(e) => return Err(end_unobserved(lock, program, pid, e)),
    };
    // The program's own end does not show that the work it started ended: a process it left in
    // its group keeps the slot, and so does a group that could not be read. Only a system with
    // no reader at all has nothing but the observed end to go by.
    let release = match table.group_members(pid) {
        Ok(left) if !left.is_empty() => {
            lock.keep();
            Release::StillRunning(left)
        }
        Ok(_) => lock.release(),
        Err(e) if table.has_reader() => {
            let seen = Seen {
                holder: lock.line.trim_end().to_owned(),
                text: None,
                since: fs::metadata(dir.join(HOLDER_FILE))
                    .and_then(|m| m.modified())
                    .ok(),
                file_clock: false,
                folder: None,
                verdict: Verdict::Unsure(e.clone()),
            };
            let why = format!(
                "held: its program ended, but its process group could not be read ({e}), so \
                 the end of its work is not proven"
            );
            record_idle(dir, &held_idle(dir, &seen, &why));
            lock.keep();
            Release::Unread(e)
        }
        Err(e) => {
            eprintln!(
                "heavy-run: warning: this system has no process table reader ({e}); the slot is \
                 released on the program's own end"
            );
            lock.release()
        }
    };
    if let Some(w) = release.warning(dir) {
        eprintln!("{w}");
    }
    Ok(Outcome::Ran {
        code: exit_code(status),
        release,
    })
}

/// The program started as process `pid`, but waiting for it failed with `err`. It may still
/// run, so the lock is kept and its guard disarmed. A later run frees it once its work is proven
/// ended, which needs the program recorded in the holder line.
fn end_unobserved(lock: Lock, program: &str, pid: u32, err: std::io::Error) -> anyhow::Error {
    let dir = lock.keep();
    anyhow::Error::new(err).context(format!(
        "`{program}` was started as process {pid}, but its end could not be observed; the lock \
         {} is kept: a later run frees it once its work is proven ended",
        dir.display()
    ))
}

/// The program's exit code; a death by signal gives 128 plus its number, as a shell reports it.
pub fn exit_code(status: ExitStatus) -> i32 {
    #[cfg(unix)]
    let signal = std::os::unix::process::ExitStatusExt::signal(&status);
    #[cfg(not(unix))]
    let signal: Option<i32> = None;
    status.code().or(signal.map(|s| 128 + s)).unwrap_or(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::collections::HashMap;
    use std::sync::mpsc;
    use std::thread;

    #[cfg(unix)]
    #[test]
    fn spawned_command_does_not_inherit_unlisted_parent_names() {
        assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some());
        let output = own_group("/usr/bin/env", &[], Setup::default())
            .unwrap()
            .output()
            .unwrap();
        assert!(output.status.success());
        let has = |prefix: &[u8]| {
            output
                .stdout
                .split(|b| *b == b'\n')
                .any(|line| line.starts_with(prefix))
        };
        assert!(!has(b"CARGO_MANIFEST_DIR="));
        assert!(has(b"HOME="));
    }

    #[test]
    fn explicit_setup_wins_over_an_inherited_name() {
        let setup = Setup {
            env: vec![("HOME".into(), "/explicit".into())],
            ..Setup::default()
        };
        let child: HashMap<_, _> = setup
            .child_env([("HOME".into(), "/parent".into())])
            .collect();
        assert_eq!(child[std::ffi::OsStr::new("HOME")], "/explicit");
    }

    #[test]
    fn route_two_keeps_build_paths_but_not_session_data() {
        let caller = [
            ("SOME_OTHER_TOOL_DIR", "/live"),
            ("lower_case", "ambient"),
            ("EMPTY", ""),
            ("UNLISTED", "ambient"),
            ("PATH", "/bin"),
            ("HOME", "/home"),
            ("CARGO_TARGET_DIR", "/clone"),
            ("CASCADE_SCRATCH_ROOT", "/scratch"),
        ];
        let setup = Setup {
            env: vec![("RUSTDOCFLAGS".into(), "-D warnings".into())],
            ..Setup::default()
        };
        let child: HashMap<_, _> = setup
            .child_env(caller.map(|(k, v)| (k.into(), v.into())))
            .collect();
        assert_eq!(
            child,
            HashMap::from([
                ("PATH".into(), "/bin".into()),
                ("HOME".into(), "/home".into()),
                ("CARGO_TARGET_DIR".into(), "/clone".into()),
                ("CASCADE_SCRATCH_ROOT".into(), "/scratch".into()),
                ("RUSTDOCFLAGS".into(), "-D warnings".into()),
            ])
        );
    }

    /// `sh -c <script>` with `args` as `$1`, `$2`, ...
    fn sh(script: &str, args: &[&Path]) -> Vec<String> {
        let mut c = vec!["sh".into(), "-c".into(), script.into(), "sh".into()];
        c.extend(args.iter().map(|a| a.display().to_string()));
        c
    }

    /// A temporary folder and the slots' lock paths inside it, in slot order, not yet made.
    fn volume() -> (tempfile::TempDir, Vec<PathBuf>) {
        let d = tempfile::tempdir().unwrap();
        let dirs = LOCK_DIRS.iter().map(|name| d.path().join(name)).collect();
        (d, dirs)
    }

    /// A lock another session holds, made by hand.
    fn held_by(dir: &Path, line: &str) {
        fs::create_dir(dir).unwrap();
        fs::write(dir.join(HOLDER_FILE), line).unwrap();
    }

    #[test]
    fn there_are_two_slots_in_order() {
        assert_eq!(LOCK_DIRS, ["fable-heavy-1.lock", "fable-heavy-2.lock"]);
    }

    #[test]
    fn a_free_lock_is_taken_named_and_released_after_the_program() {
        let (d, dirs) = volume();
        let dir = &dirs[0];
        let seen = d.path().join("seen");
        let outcome = heavy_run(
            &dirs,
            "me",
            None,
            &sh(r#"cat "$1/holder" > "$2""#, &[dir, &seen]),
            &Fake::alive(),
        )
        .unwrap();
        assert_eq!(
            outcome,
            Outcome::Ran {
                code: 0,
                release: Release::Released
            }
        );
        let line = fs::read_to_string(&seen).expect("the program ran and read the holder");
        assert!(
            line.starts_with(&format!("me pid={} start=7 token=", std::process::id())),
            "{line:?}"
        );
        assert!(
            line.ends_with('\n') && line.lines().count() == 1,
            "{line:?}"
        );
        assert!(!dir.exists(), "the lock is gone after the run");
        assert!(!dirs[1].exists(), "the second slot was never made");
    }

    #[test]
    fn the_second_slot_is_taken_when_the_first_is_held_and_only_it_is_released() {
        let (d, dirs) = volume();
        held_by(&dirs[0], "other pid=1 token=x\n");
        let seen = d.path().join("seen");
        let outcome = heavy_run(
            &dirs,
            "me",
            None,
            &sh(r#"cat "$1/holder" > "$2""#, &[&dirs[1], &seen]),
            &Fake::alive(),
        )
        .unwrap();
        assert_eq!(
            outcome,
            Outcome::Ran {
                code: 0,
                release: Release::Released
            }
        );
        let line = fs::read_to_string(&seen).expect("the program ran and read slot 2's holder");
        assert!(line.starts_with("me pid="), "{line:?}");
        assert!(
            !dirs[1].exists(),
            "the slot this run took is gone after the run"
        );
        assert_eq!(
            fs::read_to_string(dirs[0].join(HOLDER_FILE)).unwrap(),
            "other pid=1 token=x\n",
            "the first slot's holder is untouched"
        );
    }

    #[test]
    fn releasing_the_first_slot_leaves_a_held_second_slot_untouched() {
        let (_d, dirs) = volume();
        held_by(&dirs[1], "other pid=2 token=y\n");
        let outcome = heavy_run(&dirs, "me", None, &sh("exit 0", &[]), &Fake::alive()).unwrap();
        assert_eq!(
            outcome,
            Outcome::Ran {
                code: 0,
                release: Release::Released
            }
        );
        assert!(!dirs[0].exists(), "the slot this run took is gone");
        assert_eq!(
            fs::read_to_string(dirs[1].join(HOLDER_FILE)).unwrap(),
            "other pid=2 token=y\n",
            "the other slot's holder is untouched"
        );
        assert_eq!(fs::read_dir(&dirs[1]).unwrap().count(), 1);
    }

    #[test]
    fn every_slot_held_refuses_the_run_names_each_holder_and_stays_untouched() {
        let (d, dirs) = volume();
        let lines = ["other pid=1 token=x\n", "other pid=2 token=y\n"];
        for (dir, line) in dirs.iter().zip(lines) {
            held_by(dir, line);
        }
        let marker = d.path().join("ran");
        let outcome = heavy_run(
            &dirs,
            "me",
            None,
            &sh(r#"touch "$1""#, &[&marker]),
            &Fake::alive(),
        )
        .unwrap();
        assert_eq!(
            outcome,
            Outcome::Refused {
                holders: vec!["other pid=1 token=x".into(), "other pid=2 token=y".into()]
            }
        );
        assert!(!marker.exists(), "the program never ran");
        for (dir, line) in dirs.iter().zip(lines) {
            assert_eq!(fs::read_to_string(dir.join(HOLDER_FILE)).unwrap(), line);
            assert_eq!(
                fs::read_dir(dir).unwrap().count(),
                1,
                "only the holder file"
            );
        }
    }

    #[test]
    fn a_failing_program_gives_its_code_and_the_lock_is_released() {
        let (_d, dirs) = volume();
        let outcome = heavy_run(&dirs, "me", None, &sh("exit 3", &[]), &Fake::alive()).unwrap();
        assert_eq!(
            outcome,
            Outcome::Ran {
                code: 3,
                release: Release::Released
            }
        );
        assert!(!dirs[0].exists());
    }

    #[test]
    fn a_holder_rewritten_by_someone_else_is_left_in_place_and_reported() {
        let (_d, dirs) = volume();
        let dir = &dirs[0];
        // The program waits, a bounded time, until the run recorded it, so its write is the
        // last one and the release finds it.
        let script = r#"i=0
until grep -q pgid= "$1/holder" || [ "$i" -ge 1000 ]; do i=$((i + 1)); sleep 0.01; done
printf 'someone else\n' > "$1/holder""#;
        let outcome = heavy_run(&dirs, "me", None, &sh(script, &[dir]), &Fake::alive()).unwrap();
        let release = Release::NotOurs("someone else\n".into());
        let warning = release.warning(dir).unwrap();
        assert!(warning.contains("someone else"), "{warning}");
        assert_eq!(outcome, Outcome::Ran { code: 0, release });
        assert_eq!(
            fs::read_to_string(dir.join(HOLDER_FILE)).unwrap(),
            "someone else\n",
            "nothing was removed"
        );
    }

    #[test]
    fn a_program_that_cannot_start_is_an_error_and_the_lock_is_released() {
        let (d, dirs) = volume();
        let missing = d.path().join("no-such-program").display().to_string();
        let err = heavy_run(&dirs, "me", None, &[missing], &Fake::alive()).unwrap_err();
        assert!(format!("{err:#}").contains("could not start"), "{err:#}");
        assert!(!dirs[0].exists(), "the lock is released");
    }

    #[test]
    fn an_unobserved_end_keeps_the_lock_and_names_the_process() {
        let (_d, dirs) = volume();
        let dir = &dirs[0];
        let lock = take(dir, "me", Some(7)).unwrap().expect("a free lock");
        let wait_error = std::io::Error::other("made-up wait error");
        let err = end_unobserved(lock, "prog", 4242, wait_error);
        let text = format!("{err:#}");
        for part in [
            "`prog` was started as process 4242",
            "its end could not be observed",
            "is kept",
            "once its work is proven ended",
            "made-up wait error",
        ] {
            assert!(text.contains(part), "{part:?} missing from {text}");
        }
        assert!(text.contains(&dir.display().to_string()), "{text}");
        let line = fs::read_to_string(dir.join(HOLDER_FILE)).expect("the holder file stays");
        assert!(line.starts_with("me pid="), "{line:?}");
    }

    /// A checkout whose [`ROOT_FILE`] holds `text`.
    fn checkout_with(text: &str) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir(d.path().join(".hylla")).unwrap();
        fs::write(d.path().join(ROOT_FILE), text).unwrap();
        d
    }

    /// A `lock_root` line naming `dir`, as a TOML literal string.
    fn declaring(dir: &Path) -> String {
        format!("{ROOT_KEY} = '{}'\n", dir.display())
    }

    #[test]
    fn a_declared_absolute_root_is_taken_as_written() {
        assert_eq!(
            lock_root_from("lock_root = \"/Volumes/HyllaBuild\"\n"),
            Ok(PathBuf::from("/Volumes/HyllaBuild"))
        );
    }

    #[test]
    fn a_root_file_without_the_key_is_refused() {
        for text in ["", "# nothing here\n"] {
            let why = lock_root_from(text).expect_err(text);
            assert!(why.contains("has no `lock_root` key"), "{why}");
        }
    }

    #[test]
    fn a_relative_root_is_refused_not_resolved() {
        for value in ["HyllaBuild", "./HyllaBuild", "../HyllaBuild"] {
            let why = lock_root_from(&format!("lock_root = {value:?}")).expect_err(value);
            assert!(why.contains("not an absolute path"), "{why}");
            assert!(why.contains(value), "{why}");
        }
    }

    #[test]
    fn a_root_with_a_parent_part_is_refused() {
        let why = lock_root_from("lock_root = \"/Volumes/x/../HyllaBuild\"").unwrap_err();
        assert!(why.contains("contains `..`"), "{why}");
    }

    #[test]
    fn an_empty_root_is_refused() {
        let why = lock_root_from("lock_root = \"\"").unwrap_err();
        assert!(why.contains("empty"), "{why}");
    }

    #[test]
    fn an_unknown_key_is_refused_so_a_typo_is_not_ignored() {
        let why = lock_root_from("lock_root = \"/v\"\nlock_rot = \"/w\"\n").unwrap_err();
        assert!(why.contains("unknown key `lock_rot`"), "{why}");
        let why = lock_root_from("lock_rot = \"/w\"\n").unwrap_err();
        assert!(why.contains("unknown key `lock_rot`"), "{why}");
    }

    #[test]
    fn a_root_file_that_is_not_toml_or_not_a_string_is_refused() {
        let why = lock_root_from("lock_root = /Volumes/HyllaBuild").unwrap_err();
        assert!(why.contains("cannot be parsed"), "{why}");
        let why = lock_root_from("lock_root = 1").unwrap_err();
        assert!(why.contains("not a string"), "{why}");
    }

    #[test]
    fn a_declared_root_must_be_an_existing_folder() {
        let volume = tempfile::tempdir().unwrap();
        let d = checkout_with(&declaring(volume.path()));
        assert_eq!(
            lock_dirs(d.path()).unwrap(),
            LOCK_DIRS
                .iter()
                .map(|name| volume.path().join(name))
                .collect::<Vec<_>>(),
            "every slot's lock folder stands in the declared root, in order"
        );
        let a_file = volume.path().join("a-file");
        fs::write(&a_file, "").unwrap();
        for (wrong, what) in [
            (volume.path().join("missing"), "does not exist"),
            (a_file, "is not a folder"),
        ] {
            let d = checkout_with(&declaring(&wrong));
            let why = lock_root_in(&d.path().join(ROOT_FILE)).unwrap_err();
            assert!(why.contains(&wrong.display().to_string()), "{why}");
            assert!(why.contains(what), "{why}");
        }
    }

    #[test]
    fn a_missing_root_file_is_refused_with_what_to_write() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join(ROOT_FILE);
        let why = lock_root_in(&file).unwrap_err();
        let shown = file.display().to_string();
        for part in [
            shown.as_str(),
            "is missing",
            "runs nothing",
            r#"Write lock_root = "/Volumes/HyllaBuild" into .hylla/heavy-run.toml"#,
        ] {
            assert!(why.contains(part), "{part:?} missing from {why}");
        }
        assert!(
            lock_dirs(d.path()).is_err(),
            "nothing runs without the file"
        );
    }

    #[test]
    fn status_names_a_free_and_a_held_lock_and_removes_nothing() {
        let (_d, dirs) = volume();
        let dir = &dirs[0];
        let table = Fake::alive();
        assert_eq!(status(dir, &table), format!("free: {}", dir.display()));
        fs::create_dir(dir).unwrap();
        assert_eq!(
            status(dir, &table),
            format!(
                "held: {} by no holder file (unsure: {NO_HOLDER}; it stays held)",
                dir.display()
            )
        );
        fs::write(dir.join(HOLDER_FILE), "other pid=1 token=x\n").unwrap();
        assert_eq!(
            status(dir, &table),
            format!("held: {} by other pid=1 token=x", dir.display())
        );
        assert!(dir.join(HOLDER_FILE).is_file(), "status removed nothing");
    }

    #[test]
    fn statuses_name_every_slot_in_order_and_remove_nothing() {
        let (_d, dirs) = volume();
        let table = Fake::alive();
        assert_eq!(
            statuses(&dirs, &table),
            format!("free: {}\nfree: {}", dirs[0].display(), dirs[1].display())
        );
        held_by(&dirs[1], "other pid=2 token=y\n");
        assert_eq!(
            statuses(&dirs, &table),
            format!(
                "free: {}\nheld: {} by other pid=2 token=y",
                dirs[0].display(),
                dirs[1].display()
            )
        );
        held_by(&dirs[0], "other pid=1 token=x\n");
        assert_eq!(
            statuses(&dirs, &table),
            format!(
                "held: {} by other pid=1 token=x\nheld: {} by other pid=2 token=y",
                dirs[0].display(),
                dirs[1].display()
            )
        );
        for dir in &dirs {
            assert!(dir.join(HOLDER_FILE).is_file(), "status removed nothing");
        }
    }

    /// The pause tells a helper thread every slot was seen held; the helper then frees the
    /// second slot the way a person would. The wait has no timing to miss: it tries until a
    /// folder is gone, and takes whichever slot freed, leaving the still-held first slot alone.
    #[test]
    fn wait_takes_whichever_slot_frees_first() {
        let (d, dirs) = volume();
        held_by(&dirs[0], "first\n");
        held_by(&dirs[1], "other\n");
        let dir = &dirs[1];
        let (seen, seen_by_helper) = mpsc::channel::<()>();
        let helper = {
            let dir = dir.clone();
            thread::spawn(move || {
                seen_by_helper.recv().unwrap();
                fs::remove_file(dir.join(HOLDER_FILE)).unwrap();
                fs::remove_dir(&dir).unwrap();
            })
        };
        let mut pauses = 0;
        let mut pause_fn = || {
            pauses += 1;
            if pauses == 1 {
                seen.send(()).unwrap();
            }
            thread::sleep(Duration::from_millis(1));
        };
        let pause: &mut dyn FnMut() = &mut pause_fn;
        let marker = d.path().join("ran");
        let script = r#"cat "$1/holder" > "$2""#;
        let outcome = heavy_run(
            &dirs,
            "me",
            Some(pause),
            &sh(script, &[dir, &marker]),
            &Fake::alive(),
        )
        .unwrap();
        helper.join().unwrap();
        assert!(pauses >= 1, "the run waited");
        assert_eq!(
            outcome,
            Outcome::Ran {
                code: 0,
                release: Release::Released
            }
        );
        let line = fs::read_to_string(&marker).expect("the program ran once a slot was free");
        assert!(
            line.starts_with("me pid="),
            "it ran in the freed slot: {line:?}"
        );
        assert!(!dir.exists());
        assert_eq!(
            fs::read_to_string(dirs[0].join(HOLDER_FILE)).unwrap(),
            "first\n",
            "the still-held slot is untouched"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_death_by_signal_maps_to_128_plus_the_signal() {
        let status = Command::new("sh")
            .args(["-c", "kill -TERM $$"])
            .status()
            .unwrap();
        assert_eq!(exit_code(status), 143);
    }

    #[test]
    fn the_command_line_takes_a_run_or_status_alone() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(parse_args(&args(&["--status"])).unwrap(), Cmd::Status);
        assert_eq!(
            parse_args(&args(&[
                "--holder", "me", "--wait", "--", "cargo", "x", "--", "y"
            ]))
            .unwrap(),
            Cmd::Run {
                holder: "me".into(),
                wait: true,
                command: args(&["cargo", "x", "--", "y"]),
            }
        );
        assert!(
            parse_args(&args(&["--holder", "me"])).is_err(),
            "no program"
        );
        assert!(
            parse_args(&args(&["--holder", "me", "--"])).is_err(),
            "no program"
        );
        assert!(parse_args(&args(&["--", "cargo"])).is_err(), "no holder");
        assert!(parse_args(&args(&["--holder", "--wait", "--", "cargo"])).is_err());
        assert!(parse_args(&args(&["--status", "--holder", "me"])).is_err());
        assert!(parse_args(&args(&["--status", "--", "cargo"])).is_err());
        assert!(
            parse_args(&args(&["--holder", "ada run=r1", "--", "cargo"])).is_err(),
            "a holder in the run service's shape"
        );
    }

    /// Writes half of the line, then fails, as a full disk mid-write does.
    fn write_half_then_fail(path: &Path, text: &[u8]) -> io::Result<()> {
        fs::write(path, &text[..text.len() / 2])?;
        Err(io::Error::other("made-up short write"))
    }

    fn refuse_rename(_: &Path, _: &Path) -> io::Result<()> {
        Err(io::Error::other("made-up rename failure"))
    }

    fn refuse_remove_dir(_: &Path) -> io::Result<()> {
        Err(io::Error::other("made-up remove failure"))
    }

    fn refuse_remove_file(_: &Path) -> io::Result<()> {
        Err(io::Error::other("made-up remove failure"))
    }

    fn denied(_: &Path) -> io::Result<()> {
        Err(io::Error::from(ErrorKind::PermissionDenied))
    }

    /// A folder creation that reports success and makes nothing.
    fn lying_create_dir(_: &Path) -> io::Result<()> {
        Ok(())
    }

    fn names_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_take_renames_its_full_line_into_place_and_leaves_no_temporary_file() {
        let (_d, dirs) = volume();
        let dir = &dirs[0];
        let TakeOutcome::Taken(lock) = try_take(dir, "me", &LockOps::SYSTEM) else {
            panic!("the lock was free");
        };
        assert_eq!(
            names_in(dir),
            vec![HOLDER_FILE.to_string()],
            "only the holder file"
        );
        let line = fs::read_to_string(dir.join(HOLDER_FILE)).unwrap();
        assert_eq!(line, lock.line());
        assert!(is_holder_line_of(&line, "me"), "{line:?}");
        assert_eq!(
            status(dir, &Fake::alive()),
            format!("held: {} by {}", dir.display(), line.trim_end()),
            "a queue's lock whose process runs is in use"
        );
        assert_eq!(lock.release(), Release::Released);
        assert!(!dir.exists());
    }

    #[test]
    fn a_take_writes_its_line_to_the_temporary_file_and_renames_it_into_place() {
        use std::sync::Mutex;
        static WRITTEN: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
        static RENAMED: Mutex<Vec<(PathBuf, PathBuf)>> = Mutex::new(Vec::new());
        fn recording_write(path: &Path, text: &[u8]) -> io::Result<()> {
            WRITTEN.lock().unwrap().push(path.to_path_buf());
            write_synced(path, text)
        }
        fn recording_rename(from: &Path, to: &Path) -> io::Result<()> {
            RENAMED
                .lock()
                .unwrap()
                .push((from.to_path_buf(), to.to_path_buf()));
            fs::rename(from, to)
        }
        let (_d, dirs) = volume();
        let dir = &dirs[0];
        let ops = LockOps {
            write: recording_write,
            rename: recording_rename,
            ..LockOps::SYSTEM
        };
        let TakeOutcome::Taken(lock) = try_take(dir, "me", &ops) else {
            panic!("the lock was free");
        };
        assert_eq!(*WRITTEN.lock().unwrap(), vec![dir.join(HOLDER_TEMP)]);
        assert_eq!(
            *RENAMED.lock().unwrap(),
            vec![(dir.join(HOLDER_TEMP), dir.join(HOLDER_FILE))]
        );
        assert_eq!(
            names_in(dir),
            vec![HOLDER_FILE.to_string()],
            "no temporary file"
        );
        assert_eq!(lock.release(), Release::Released);
    }

    #[test]
    fn a_failed_take_names_its_files_and_no_path() {
        let (d, dirs) = volume();
        let shown = d.path().display().to_string();
        let ops = LockOps {
            write: write_half_then_fail,
            ..LockOps::SYSTEM
        };
        match try_take(&dirs[0], "me", &ops) {
            TakeOutcome::Undone(why) => {
                assert!(why.contains(HOLDER_TEMP), "{why}");
                assert!(!why.contains(&shown), "{why}");
            }
            other => panic!("{other:?}"),
        }
        let ops = LockOps {
            write: write_half_then_fail,
            remove_dir: refuse_remove_dir,
            ..LockOps::SYSTEM
        };
        match try_take(&dirs[0], "me", &ops) {
            TakeOutcome::Uncertain { why, .. } => assert!(!why.contains(&shown), "{why}"),
            other => panic!("{other:?}"),
        }
        let err = lock_of(
            &dirs[1],
            try_take(
                &dirs[1],
                "me",
                &LockOps {
                    write: write_half_then_fail,
                    ..LockOps::SYSTEM
                },
            ),
        )
        .unwrap_err();
        let text = format!("{err:#}");
        assert!(text.contains("was removed again"), "{text}");
        assert!(
            text.contains(&dirs[1].display().to_string()),
            "the command line names the lock: {text}"
        );
    }

    #[test]
    fn a_held_folder_is_busy_and_untouched() {
        let (_d, dirs) = volume();
        held_by(&dirs[0], "other pid=1 token=x\n");
        assert!(matches!(
            try_take(&dirs[0], "me", &LockOps::SYSTEM),
            TakeOutcome::Busy
        ));
        held_by(&dirs[1], "other pid=2 token=y\n");
        assert!(matches!(
            take_first(&dirs, "me", &LockOps::SYSTEM),
            TakeOutcome::Busy
        ));
        for dir in &dirs {
            assert_eq!(names_in(dir), vec![HOLDER_FILE.to_string()]);
        }
    }

    #[test]
    fn a_failed_folder_creation_made_nothing() {
        let (d, dirs) = volume();
        let ops = LockOps {
            create_dir: denied,
            ..LockOps::SYSTEM
        };
        match try_take(&dirs[0], "me", &ops) {
            TakeOutcome::FailedBeforeCreate(e) => {
                assert_eq!(e.kind(), ErrorKind::PermissionDenied, "{e}")
            }
            other => panic!("{other:?}"),
        }
        assert!(
            matches!(
                take_first(&dirs, "me", &ops),
                TakeOutcome::FailedBeforeCreate(_)
            ),
            "a failed try stops the take"
        );
        assert_eq!(
            fs::read_dir(d.path()).unwrap().count(),
            0,
            "nothing was made"
        );
    }

    #[test]
    fn a_short_holder_write_with_a_good_cleanup_leaves_nothing() {
        let (d, dirs) = volume();
        for ops in [
            LockOps {
                write: write_half_then_fail,
                ..LockOps::SYSTEM
            },
            LockOps {
                rename: refuse_rename,
                ..LockOps::SYSTEM
            },
        ] {
            match try_take(&dirs[0], "me", &ops) {
                TakeOutcome::Undone(why) => assert!(why.contains("made-up"), "{why}"),
                other => panic!("{other:?}"),
            }
            assert_eq!(fs::read_dir(d.path()).unwrap().count(), 0, "nothing stands");
        }
    }

    #[test]
    fn a_short_holder_write_whose_cleanup_fails_is_uncertain_and_left_in_place() {
        let (_d, dirs) = volume();
        let dir = &dirs[0];
        let ops = LockOps {
            write: write_half_then_fail,
            remove_dir: refuse_remove_dir,
            ..LockOps::SYSTEM
        };
        match try_take(dir, "me", &ops) {
            TakeOutcome::Uncertain { slot, why } => {
                assert_eq!(&slot, dir);
                assert!(why.contains("made-up short write"), "{why}");
                assert!(why.contains("may still stand"), "{why}");
            }
            other => panic!("{other:?}"),
        }
        assert!(dir.is_dir(), "the folder stays");
        assert!(
            !dir.join(HOLDER_FILE).exists(),
            "no part line is a holder file"
        );
        assert_eq!(
            status(dir, &Fake::alive()),
            format!(
                "held: {} by no holder file (unsure: {NO_HOLDER}; it stays held)",
                dir.display()
            )
        );
        let ops = LockOps {
            write: write_half_then_fail,
            remove_file: refuse_remove_file,
            ..LockOps::SYSTEM
        };
        assert!(matches!(
            try_take(&dirs[1], "me", &ops),
            TakeOutcome::Uncertain { .. }
        ));
        assert!(
            dirs[1].join(HOLDER_TEMP).is_file(),
            "the part file stays with its folder"
        );
        assert!(!dirs[1].join(HOLDER_FILE).exists());
    }

    #[test]
    fn a_failed_cleanup_never_removes_another_holders_file() {
        let (_d, dirs) = volume();
        let dir = &dirs[0];
        held_by(dir, "other pid=1 token=x\n");
        let ops = LockOps {
            create_dir: lying_create_dir,
            write: write_half_then_fail,
            ..LockOps::SYSTEM
        };
        assert!(matches!(
            try_take(dir, "me", &ops),
            TakeOutcome::Uncertain { .. }
        ));
        assert_eq!(names_in(dir), vec![HOLDER_FILE.to_string()]);
        assert_eq!(
            fs::read_to_string(dir.join(HOLDER_FILE)).unwrap(),
            "other pid=1 token=x\n"
        );
    }

    #[test]
    fn the_command_line_names_a_lock_a_failed_take_left_in_place() {
        let (_d, dirs) = volume();
        let ops = LockOps {
            write: write_half_then_fail,
            remove_dir: refuse_remove_dir,
            ..LockOps::SYSTEM
        };
        let err = lock_of(&dirs[0], try_take(&dirs[0], "me", &ops)).unwrap_err();
        let text = format!("{err:#}");
        assert!(text.contains("was left in place"), "{text}");
        assert!(text.contains(&dirs[0].display().to_string()), "{text}");
        let ops = LockOps {
            create_dir: denied,
            ..LockOps::SYSTEM
        };
        let err = lock_of(&dirs[1], try_take(&dirs[1], "me", &ops)).unwrap_err();
        assert!(format!("{err:#}").contains("creating the lock"), "{err:#}");
    }

    #[test]
    fn only_a_whole_holder_line_of_the_name_counts() {
        let line = "ada run=r1 pid=7 token=00000000000000ff\n";
        assert!(is_holder_line_of(line, "ada run=r1"));
        for cut in 0..line.len() {
            assert!(
                !is_holder_line_of(&line[..cut], "ada run=r1"),
                "{:?}",
                &line[..cut]
            );
        }
        for other in [
            "ada run=r12 pid=7 token=00000000000000ff\n",
            "ada run=r1 pid= token=00000000000000ff\n",
            "ada run=r1 pid=7 token=00000000000000FF\n",
            "ada run=r1 pid=7 token=00000000000000ffa\n",
            "ada run=r1 pid=7x token=00000000000000ff\n",
        ] {
            assert!(!is_holder_line_of(other, "ada run=r1"), "{other:?}");
        }
    }

    /// A process table the test writes. A pid absent from `starts` is gone, a group absent from
    /// `groups` has the members in `lingering`, and `broken` makes every read fail.
    #[derive(Default)]
    struct Fake {
        starts: HashMap<u32, u64>,
        groups: HashMap<u32, Vec<u32>>,
        /// Members every group absent from `groups` reads as having.
        lingering: Vec<u32>,
        broken: bool,
        /// The system has no reader: every group read fails and `has_reader` says so.
        no_reader: bool,
    }

    impl Fake {
        /// This process and the pids 1 and 2 live, each started at 7.
        fn alive() -> Fake {
            let mut fake = Fake::default();
            for pid in [std::process::id(), 1, 2] {
                fake.starts.insert(pid, 7);
            }
            fake
        }
    }

    impl ProcTable for Fake {
        fn start_time(&self, pid: u32) -> Result<Option<u64>, String> {
            if self.broken {
                return Err("made-up table error".to_owned());
            }
            Ok(self.starts.get(&pid).copied())
        }

        fn has_reader(&self) -> bool {
            !self.no_reader
        }

        fn group_members(&self, pgid: u32) -> Result<Vec<u32>, String> {
            if self.broken || self.no_reader {
                return Err("made-up table error".to_owned());
            }
            Ok(self
                .groups
                .get(&pgid)
                .cloned()
                .unwrap_or_else(|| self.lingering.clone()))
        }
    }

    /// The wrapper of a made-up hold; no real process has this pid.
    const WRAPPER: u32 = 4_000_001;

    /// The program of a made-up hold; no real process has this pid.
    const PROGRAM: u32 = 4_000_002;

    /// A hold in this tool's format whose wrapper started at 5, with its program, started at 6,
    /// recorded or not.
    fn hold(program: bool) -> String {
        HolderLine {
            name: "gone".to_owned(),
            wrapper: WRAPPER,
            wrapper_start: Some(5),
            token: 0xabc,
            program: program.then_some(Program {
                pid: PROGRAM,
                start: Some(6),
                pgid: PROGRAM,
            }),
        }
        .to_string()
    }

    /// Both slots held by `lines`, in slot order.
    fn held_slots(lines: [&str; 2]) -> (tempfile::TempDir, Vec<PathBuf>) {
        let (d, dirs) = volume();
        for (dir, line) in dirs.iter().zip(lines) {
            held_by(dir, line);
        }
        (d, dirs)
    }

    /// Runs under `table` and asserts the run was refused, nothing ran and each slot still holds
    /// only its line of `lines`.
    fn assert_refused(d: &tempfile::TempDir, dirs: &[PathBuf], lines: [&str; 2], table: &Fake) {
        let marker = d.path().join("ran");
        let outcome = heavy_run(dirs, "me", None, &sh(r#"touch "$1""#, &[&marker]), table).unwrap();
        let holders = lines.iter().map(|l| l.trim_end().to_owned()).collect();
        assert_eq!(outcome, Outcome::Refused { holders });
        assert!(!marker.exists(), "the program never ran");
        for (dir, line) in dirs.iter().zip(lines) {
            assert_eq!(fs::read_to_string(dir.join(HOLDER_FILE)).unwrap(), line);
            assert_eq!(
                fs::read_dir(dir).unwrap().count(),
                1,
                "only the holder file"
            );
        }
    }

    /// The lines of the audit file in the lock root `d`; none when it was never written.
    fn records(d: &tempfile::TempDir) -> Vec<String> {
        match fs::read_to_string(d.path().join(AUDIT_FILE)) {
            Ok(text) => text.lines().map(str::to_owned).collect(),
            Err(e) if e.kind() == ErrorKind::NotFound => Vec::new(),
            Err(e) => panic!("the audit file cannot be read: {e}"),
        }
    }

    #[test]
    fn an_ended_hold_is_freed_recorded_and_then_taken() {
        let line = hold(true);
        let (d, dirs) = held_slots([line.as_str(), "other pid=1 token=x\n"]);
        let seen = d.path().join("seen");
        let outcome = heavy_run(
            &dirs,
            "me",
            None,
            &sh(r#"cat "$1/holder" > "$2""#, &[&dirs[0], &seen]),
            &Fake::alive(),
        )
        .unwrap();
        assert_eq!(
            outcome,
            Outcome::Ran {
                code: 0,
                release: Release::Released
            }
        );
        let ran = fs::read_to_string(&seen).expect("the program ran in the freed slot");
        assert!(ran.starts_with("me pid="), "{ran:?}");
        let records = records(&d);
        assert_eq!(records.len(), 1, "{records:?}");
        let record = &records[0];
        for part in [
            "held-idle slot=fable-heavy-1.lock holder=",
            line.trim_end(),
            " since=",
            " reason=\"freed: ",
        ] {
            assert!(record.contains(part), "{part:?} missing from {record}");
        }
        assert!(!record.contains("since=unknown"), "{record}");
        assert!(!dirs[0].exists(), "the run released the slot it took");
        assert_eq!(
            fs::read_to_string(dirs[1].join(HOLDER_FILE)).unwrap(),
            "other pid=1 token=x\n"
        );
    }

    #[test]
    fn a_gone_wrapper_whose_program_group_has_a_member_stays_held() {
        let line = hold(true);
        let lines = [line.as_str(), "other pid=1 token=x\n"];
        let (d, dirs) = held_slots(lines);
        let mut table = Fake::alive();
        table.groups.insert(PROGRAM, vec![PROGRAM + 1]);
        assert_refused(&d, &dirs, lines, &table);
        assert!(records(&d).is_empty());
    }

    #[test]
    fn a_hold_whose_wrapper_lives_stays_held() {
        let line = hold(true);
        let lines = [line.as_str(), "other pid=1 token=x\n"];
        let (d, dirs) = held_slots(lines);
        let mut table = Fake::alive();
        table.starts.insert(WRAPPER, 5);
        assert_refused(&d, &dirs, lines, &table);
        assert!(records(&d).is_empty());
    }

    #[test]
    fn a_program_that_left_its_empty_group_but_still_runs_stays_held() {
        let line = hold(true);
        let lines = [line.as_str(), "other pid=1 token=x\n"];
        let (d, dirs) = held_slots(lines);
        let mut table = Fake::alive();
        table.starts.insert(PROGRAM, 6);
        assert_refused(&d, &dirs, lines, &table);
        assert!(records(&d).is_empty());
    }

    #[test]
    fn a_reused_wrapper_pid_with_another_start_time_and_an_empty_group_is_freed() {
        let line = hold(true);
        let (d, dirs) = held_slots([line.as_str(), "other pid=1 token=x\n"]);
        let mut table = Fake::alive();
        table.starts.insert(WRAPPER, 99);
        let outcome = heavy_run(&dirs, "me", None, &sh("exit 0", &[]), &table).unwrap();
        assert_eq!(
            outcome,
            Outcome::Ran {
                code: 0,
                release: Release::Released
            }
        );
        let records = records(&d);
        assert_eq!(records.len(), 1, "{records:?}");
        assert!(records[0].contains("reason=\"freed: "), "{}", records[0]);
        assert!(!dirs[0].exists());
    }

    #[test]
    fn an_old_format_line_whose_process_is_gone_stays_held_and_is_recorded_once_per_refusal() {
        let lines = [
            "old pid=4000001 token=x\n",
            "other run=x pid=4000002 token=y\n",
        ];
        let (d, dirs) = held_slots(lines);
        let table = Fake::alive();
        assert_refused(&d, &dirs, lines, &table);
        let first = records(&d);
        assert_eq!(first.len(), 2, "one record per slot: {first:?}");
        for (record, slot) in first.iter().zip(LOCK_DIRS) {
            for part in [
                format!("held-idle slot={slot} holder="),
                "not in this tool's current format".to_owned(),
                "a person must free it".to_owned(),
            ] {
                assert!(record.contains(&part), "{part:?} missing from {record}");
            }
        }
        assert_refused(&d, &dirs, lines, &table);
        assert_eq!(records(&d).len(), 4, "each refusal records each slot");
    }

    #[test]
    fn a_wait_records_a_hold_with_no_work_once() {
        let lines = ["old pid=4000001 token=x\n", "other pid=1 token=y\n"];
        let (d, dirs) = held_slots(lines);
        let second = dirs[1].clone();
        let mut pauses = 0;
        let mut pause_fn = || {
            pauses += 1;
            if pauses == 3 {
                fs::remove_file(second.join(HOLDER_FILE)).unwrap();
                fs::remove_dir(&second).unwrap();
            }
        };
        let pause: &mut dyn FnMut() = &mut pause_fn;
        let outcome =
            heavy_run(&dirs, "me", Some(pause), &sh("exit 0", &[]), &Fake::alive()).unwrap();
        assert_eq!(pauses, 3, "the run waited until the second slot was freed");
        assert_eq!(
            outcome,
            Outcome::Ran {
                code: 0,
                release: Release::Released
            }
        );
        assert_eq!(records(&d).len(), 1, "one record in the whole wait");
        assert_eq!(
            fs::read_to_string(dirs[0].join(HOLDER_FILE)).unwrap(),
            lines[0]
        );
    }

    #[test]
    fn an_old_format_line_whose_process_lives_stays_held_with_no_record() {
        let lines = ["other pid=1 token=x\n", "other pid=2 token=y\n"];
        let (d, dirs) = held_slots(lines);
        assert_refused(&d, &dirs, lines, &Fake::alive());
        assert!(records(&d).is_empty());
    }

    #[test]
    fn a_line_whose_program_was_not_recorded_stays_held_when_its_wrapper_is_gone() {
        let line = hold(false);
        let lines = [line.as_str(), "other pid=1 token=x\n"];
        let (d, dirs) = held_slots(lines);
        let table = Fake::alive();
        assert_refused(&d, &dirs, lines, &table);
        assert!(records(&d).is_empty(), "its program may still run");
        let shown = status(&dirs[0], &table);
        assert!(shown.contains(" (unsure: "), "{shown}");
        assert!(shown.contains("never recorded its program"), "{shown}");
    }

    #[test]
    fn a_process_table_error_keeps_every_hold_with_no_record() {
        let line = hold(true);
        let lines = [line.as_str(), "old pid=4000001 token=x\n"];
        let (d, dirs) = held_slots(lines);
        let table = Fake {
            broken: true,
            ..Fake::default()
        };
        assert_refused(&d, &dirs, lines, &table);
        assert!(records(&d).is_empty());
        let shown = statuses(&dirs, &table);
        let note = " (unsure: the process table could not be read: made-up table error; it stays \
                    held)";
        assert_eq!(shown.matches(note).count(), 2, "{shown}");
    }

    #[test]
    fn a_line_whose_group_is_not_its_programs_stays_held() {
        let line = hold(true).replace(&format!("pgid={PROGRAM}"), "pgid=4000003");
        assert!(HolderLine::parse(&line).is_some(), "{line}");
        let lines = [line.as_str(), "other pid=1 token=x\n"];
        let (d, dirs) = held_slots(lines);
        let table = Fake::alive();
        assert_refused(&d, &dirs, lines, &table);
        assert!(records(&d).is_empty());
        let shown = status(&dirs[0], &table);
        assert!(shown.contains(" (unsure: "), "{shown}");
        assert!(shown.contains("not the group of its program"), "{shown}");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_where_a_slot_would_be_is_held_and_nothing_behind_it_changes() {
        let d = tempfile::tempdir().unwrap();
        let behind = d.path().join("elsewhere");
        fs::create_dir(&behind).unwrap();
        let line = hold(true);
        fs::write(behind.join(HOLDER_FILE), &line).unwrap();
        let dirs = vec![d.path().join(LOCK_DIRS[0])];
        std::os::unix::fs::symlink(&behind, &dirs[0]).unwrap();
        let table = Fake::alive();
        assert_eq!(
            judge(&line, &table),
            Verdict::Ended,
            "the line alone is ended"
        );
        let marker = d.path().join("ran");
        let outcome =
            heavy_run(&dirs, "me", None, &sh(r#"touch "$1""#, &[&marker]), &table).unwrap();
        assert!(matches!(outcome, Outcome::Refused { .. }), "{outcome:?}");
        assert!(!marker.exists(), "nothing ran");
        assert_eq!(fs::read_to_string(behind.join(HOLDER_FILE)).unwrap(), line);
        assert_eq!(fs::read_dir(&behind).unwrap().count(), 1);
        assert!(records(&d).is_empty());
        let shown = status(&dirs[0], &table);
        assert!(shown.contains("not a folder of its own"), "{shown}");
    }

    #[test]
    fn a_free_of_another_folder_than_the_one_read_removes_nothing() {
        let (_d, dirs) = volume();
        let line = hold(true);
        held_by(&dirs[0], &line);
        held_by(&dirs[1], &line);
        let other = folder_id(&dirs[1]).unwrap();
        assert_eq!(free(&dirs[0], &line, other), Freed::Changed);
        assert_eq!(fs::read_to_string(dirs[0].join(HOLDER_FILE)).unwrap(), line);
        assert_eq!(fs::read_dir(&dirs[0]).unwrap().count(), 1);
    }

    #[test]
    fn a_program_that_ends_with_its_group_still_live_keeps_its_slot() {
        let (_d, dirs) = volume();
        let table = Fake {
            lingering: vec![4_000_009],
            ..Fake::alive()
        };
        let outcome = heavy_run(&dirs, "me", None, &sh("exit 0", &[]), &table).unwrap();
        assert_eq!(
            outcome,
            Outcome::Ran {
                code: 0,
                release: Release::StillRunning(vec![4_000_009])
            }
        );
        let kept = fs::read_to_string(dirs[0].join(HOLDER_FILE)).unwrap();
        let line = HolderLine::parse(&kept).expect("the kept line is in this tool's format");
        assert!(line.program.is_some(), "{kept}");
        let warning = outcome_warning(&dirs[0], &[4_000_009]);
        assert!(warning.contains("stays held"), "{warning}");
    }

    /// A table that reads pids but fails every group read, as a reader in trouble does.
    struct GroupsUnread(Fake);

    impl ProcTable for GroupsUnread {
        fn start_time(&self, pid: u32) -> Result<Option<u64>, String> {
            self.0.start_time(pid)
        }

        fn group_members(&self, _pgid: u32) -> Result<Vec<u32>, String> {
            Err("made-up group error".to_owned())
        }
    }

    #[test]
    fn a_program_whose_group_cannot_be_read_keeps_its_slot_and_is_recorded() {
        let (d, dirs) = volume();
        let table = GroupsUnread(Fake::alive());
        let outcome = heavy_run(&dirs, "me", None, &sh("exit 0", &[]), &table).unwrap();
        assert_eq!(
            outcome,
            Outcome::Ran {
                code: 0,
                release: Release::Unread("made-up group error".to_owned())
            }
        );
        let kept = fs::read_to_string(dirs[0].join(HOLDER_FILE)).unwrap();
        assert!(HolderLine::parse(&kept).is_some(), "{kept}");
        let records = records(&d);
        assert_eq!(records.len(), 1, "{records:?}");
        assert!(records[0].contains("made-up group error"), "{records:?}");
        assert!(records[0].contains("not proven"), "{records:?}");
    }

    #[test]
    fn a_program_whose_group_reads_empty_releases_its_slot() {
        let (d, dirs) = volume();
        let outcome = heavy_run(&dirs, "me", None, &sh("exit 0", &[]), &Fake::alive()).unwrap();
        assert_eq!(
            outcome,
            Outcome::Ran {
                code: 0,
                release: Release::Released
            }
        );
        assert!(!dirs[0].exists());
        assert!(records(&d).is_empty());
    }

    #[test]
    fn a_system_with_no_reader_releases_on_the_programs_own_end() {
        let (d, dirs) = volume();
        let table = Fake {
            no_reader: true,
            ..Fake::alive()
        };
        let outcome = heavy_run(&dirs, "me", None, &sh("exit 0", &[]), &table).unwrap();
        assert_eq!(
            outcome,
            Outcome::Ran {
                code: 0,
                release: Release::Released
            }
        );
        assert!(!dirs[0].exists());
        assert!(records(&d).is_empty());
    }

    /// The warning a run prints for a slot kept because `pids` of its group still run.
    fn outcome_warning(dir: &Path, pids: &[u32]) -> String {
        Release::StillRunning(pids.to_vec())
            .warning(dir)
            .unwrap_or_default()
    }

    #[test]
    fn a_hold_that_changed_after_the_read_is_not_removed() {
        let (_d, dirs) = volume();
        let dir = &dirs[0];
        held_by(dir, "new holder\n");
        assert_eq!(
            free(dir, &hold(true), folder_id(dir).unwrap()),
            Freed::Changed
        );
        assert_eq!(
            fs::read_to_string(dir.join(HOLDER_FILE)).unwrap(),
            "new holder\n"
        );
        assert_eq!(
            fs::read_dir(dir).unwrap().count(),
            1,
            "only the holder file"
        );
        fs::remove_file(dir.join(HOLDER_FILE)).unwrap();
        let folder = folder_id(dir).unwrap();
        assert_eq!(
            free(dir, "new holder\n", folder),
            Freed::Changed,
            "no holder file"
        );
        assert!(dir.exists(), "a folder with no holder file is not freed");
        fs::write(dir.join(HOLDER_FILE), "new holder\n").unwrap();
        assert_eq!(free(dir, "new holder\n", folder), Freed::Removed);
        assert!(!dir.exists());
    }

    #[test]
    fn an_ended_hold_whose_folder_holds_more_keeps_its_holder_file() {
        let (_d, dirs) = volume();
        let dir = &dirs[0];
        let line = hold(true);
        held_by(dir, &line);
        fs::write(dir.join("holder.tmp-1"), "left by a killed run\n").unwrap();
        let folder = folder_id(dir).unwrap();
        let Freed::Failed(why) = free(dir, &line, folder) else {
            panic!("a folder that holds more is not freed");
        };
        assert!(why.contains("holder.tmp-1"), "{why}");
        assert_eq!(fs::read_to_string(dir.join(HOLDER_FILE)).unwrap(), line);
        assert_eq!(
            fs::read_dir(dir).unwrap().count(),
            2,
            "nothing else was added"
        );
        fs::remove_file(dir.join("holder.tmp-1")).unwrap();
        assert_eq!(free(dir, &line, folder), Freed::Removed);
        assert!(!dir.exists());
    }

    #[test]
    fn a_held_idle_line_quotes_at_most_a_kib_of_its_holder() {
        let (_d, dirs) = volume();
        let seen = Seen {
            holder: "é".repeat(QUOTED),
            text: None,
            since: None,
            file_clock: false,
            folder: None,
            verdict: Verdict::Unsure(String::new()),
        };
        let line = held_idle(&dirs[0], &seen, "why");
        assert!(line.len() < QUOTED + 200, "{}", line.len());
        assert!(line.contains(" since=unknown reason=\"why\"\n"), "{line}");
        assert_eq!(cut("abc", 2), "ab");
        assert_eq!(cut("é", 1), "");
    }

    #[test]
    fn a_holder_file_put_back_never_replaces_one_written_meanwhile() {
        let d = tempfile::tempdir().unwrap();
        let aside = d.path().join("holder.freeing-1");
        let holder = d.path().join(HOLDER_FILE);
        fs::write(&aside, "older\n").unwrap();
        fs::write(&holder, "newer\n").unwrap();
        assert_eq!(put_back(&aside, &holder), Freed::Changed);
        assert_eq!(fs::read_to_string(&holder).unwrap(), "newer\n");
        assert!(!aside.exists());
        fs::write(&aside, "older\n").unwrap();
        fs::remove_file(&holder).unwrap();
        assert_eq!(put_back(&aside, &holder), Freed::Changed);
        assert_eq!(fs::read_to_string(&holder).unwrap(), "older\n");
        assert!(!aside.exists());
    }

    #[test]
    fn a_holder_line_round_trips_through_its_parser() {
        let lines = [
            HolderLine {
                name: "me".to_owned(),
                wrapper: 12,
                wrapper_start: Some(1_700_000_000_000_000),
                token: 0xdead_beef,
                program: None,
            },
            HolderLine {
                name: "a name pid=3 with spaces".to_owned(),
                wrapper: 12,
                wrapper_start: None,
                token: u64::MAX,
                program: Some(Program {
                    pid: 13,
                    start: None,
                    pgid: 13,
                }),
            },
            HolderLine {
                name: "fable2".to_owned(),
                wrapper: 99_999,
                wrapper_start: Some(5),
                token: 0,
                program: Some(Program {
                    pid: 100_000,
                    start: Some(6),
                    pgid: 100_000,
                }),
            },
        ];
        for line in lines {
            let text = line.to_string();
            assert!(
                text.ends_with('\n') && text.lines().count() == 1,
                "{text:?}"
            );
            assert_eq!(HolderLine::parse(&text), Some(line), "{text:?}");
        }
        for text in [
            "",
            "other pid=1 token=x\n",
            "orch run=r3 pid=5 token=0000000000000001\n",
            "me pid=12 start=5 token=0000000000000abc program=none",
            "me pid=12 start=5 token=0000000000000ABC program=none\n",
            "me pid=+12 start=5 token=0000000000000abc program=none\n",
            "me pid=0 start=5 token=0000000000000abc program=none\n",
            "pid=12 start=5 token=0000000000000abc program=none\n",
            "-me pid=12 start=5 token=0000000000000abc program=none\n",
            "me pid=12 start=5 token=0000000000000abc program=13 program-start=6\n",
            "me pid=12 start=5 token=0000000000000abc program=none\nme\n",
        ] {
            assert_eq!(HolderLine::parse(text), None, "{text:?}");
        }
        assert_eq!(old_format_pid("orch run=r3 pid=5 token=x\n"), Some(5));
        assert_eq!(old_format_pid("first\n"), None);
    }

    #[test]
    fn the_audit_file_stays_under_its_limit_and_keeps_the_newest_whole_lines() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join(AUDIT_FILE);
        for n in 0..40 {
            let line = format!("line {n:02}\n");
            append_audit(&path, &line, 64).unwrap();
            let text = fs::read_to_string(&path).unwrap();
            assert!(text.len() <= 64, "{text:?}");
            assert!(text.ends_with(&line), "{text:?}");
            assert!(text.starts_with("line "), "only whole lines: {text:?}");
        }
        assert_eq!(
            fs::read_dir(d.path()).unwrap().count(),
            1,
            "no temporary file is left"
        );
    }

    #[test]
    fn recording_the_program_rewrites_the_line_the_release_compares() {
        let (_d, dirs) = volume();
        let dir = &dirs[0];
        let mut lock = take(dir, "me", Some(7)).unwrap().expect("a free lock");
        let program = Program {
            pid: 4242,
            start: Some(9),
            pgid: 4242,
        };
        lock.record(program).unwrap();
        let line = fs::read_to_string(dir.join(HOLDER_FILE)).unwrap();
        assert_eq!(line, lock.line);
        assert_eq!(
            HolderLine::parse(&line).and_then(|h| h.program),
            Some(program)
        );
        assert_eq!(
            fs::read_dir(dir).unwrap().count(),
            1,
            "no temporary file is left"
        );
        fs::write(dir.join(HOLDER_FILE), "someone else\n").unwrap();
        assert!(lock.record(program).is_err(), "a changed line is kept");
        assert_eq!(
            fs::read_to_string(dir.join(HOLDER_FILE)).unwrap(),
            "someone else\n"
        );
        fs::write(dir.join(HOLDER_FILE), &line).unwrap();
        assert_eq!(lock.release(), Release::Released);
        assert!(!dir.exists());
    }

    #[test]
    fn a_queue_lock_records_no_program_and_keeps_its_line() {
        let (_d, dirs) = volume();
        let dir = &dirs[0];
        let TakeOutcome::Taken(mut lock) = try_take(dir, "me", &LockOps::SYSTEM) else {
            panic!("the lock was free");
        };
        let line = lock.line().to_owned();
        let program = Program {
            pid: 4242,
            start: Some(9),
            pgid: 4242,
        };
        assert!(
            lock.record(program).is_err(),
            "a queue's line names no wrapper"
        );
        assert_eq!(fs::read_to_string(dir.join(HOLDER_FILE)).unwrap(), line);
        assert_eq!(names_in(dir), vec![HOLDER_FILE.to_string()]);
        assert_eq!(lock.release(), Release::Released);
    }

    #[test]
    fn status_shows_each_verdict_and_frees_nothing() {
        let ended = hold(true);
        let unrecorded = hold(false);
        let (_d, dirs) = held_slots([ended.as_str(), unrecorded.as_str()]);
        let shown = statuses(&dirs, &Fake::alive());
        let lines: Vec<&str> = shown.lines().collect();
        assert_eq!(
            lines[0],
            format!(
                "held: {} by {}{ENDED_NOTE}",
                dirs[0].display(),
                ended.trim_end()
            )
        );
        let unsure = format!(
            "held: {} by {} (unsure: ",
            dirs[1].display(),
            unrecorded.trim_end()
        );
        assert!(lines[1].starts_with(&unsure), "{}", lines[1]);
        assert!(lines[1].ends_with("; it stays held)"), "{}", lines[1]);
        for dir in &dirs {
            assert!(dir.join(HOLDER_FILE).is_file(), "status freed nothing");
        }
        fs::write(dirs[1].join(HOLDER_FILE), "old pid=4000001 token=x\n").unwrap();
        let shown = status(&dirs[1], &Fake::alive());
        assert!(shown.ends_with("; a person must free it)"), "{shown}");
        assert!(shown.contains(" (idle: "), "{shown}");
        let mut live = Fake::alive();
        live.starts.insert(WRAPPER, 5);
        assert_eq!(
            status(&dirs[0], &live),
            format!("held: {} by {}", dirs[0].display(), ended.trim_end()),
            "a hold in use reads as before"
        );
    }

    #[test]
    fn a_setup_gives_the_program_its_folder_its_env_and_a_readable_output() {
        let (d, dirs) = volume();
        let (mut reader, writer) = io::pipe().unwrap();
        let setup = Setup {
            cwd: Some(d.path().to_path_buf()),
            env: vec![("HR_SETUP_KEY".to_owned(), "a value".to_owned())],
            output: Some(writer),
        };
        let script = r#"printf '%s|%s\n' "$HR_SETUP_KEY" "$(pwd -P)"; echo to-stderr >&2; exit 4"#;
        let got = std::thread::scope(|s| {
            let run = s.spawn(|| run_waiting(&dirs, "me", &sh(script, &[]), setup));
            let mut text = String::new();
            io::Read::read_to_string(&mut reader, &mut text).unwrap();
            (run.join().unwrap().unwrap(), text)
        });
        let folder = fs::canonicalize(d.path()).unwrap();
        assert_eq!(
            got,
            (4, format!("a value|{}\nto-stderr\n", folder.display())),
            "the program's code, its env pair, its folder, and both streams in the pipe"
        );
        for dir in &dirs {
            assert!(!dir.exists(), "the slot is released: {}", dir.display());
        }
    }

    #[test]
    fn the_program_reads_an_empty_stdin() {
        let (_d, dirs) = volume();
        let script = "read line && exit 9; exit 0";
        let outcome = heavy_run(&dirs, "me", None, &sh(script, &[]), &Fake::alive()).unwrap();
        assert!(
            matches!(outcome, Outcome::Ran { code: 0, .. }),
            "a read of stdin ends at once with nothing read: {outcome:?}"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_program_runs_in_its_own_process_group() {
        let table = RealProcTable;
        let mut command = own_group(
            "sh",
            &["-c".to_owned(), "read line".to_owned()],
            Setup::default(),
        )
        .unwrap();
        let mut child = command.stdin(std::process::Stdio::piped()).spawn().unwrap();
        let pid = child.id();
        let members = table.group_members(pid);
        let start = table.start_time(pid);
        drop(child.stdin.take());
        child.wait().unwrap();
        let members = members.unwrap();
        assert!(members.contains(&pid), "{members:?}");
        assert!(!members.contains(&std::process::id()), "{members:?}");
        assert!(matches!(start, Ok(Some(_))), "{start:?}");
        assert!(
            matches!(table.start_time(std::process::id()), Ok(Some(_))),
            "this process has a start time"
        );
        assert_eq!(
            table.group_members(pid),
            Ok(Vec::new()),
            "the group is empty once its one member ended"
        );
        assert_eq!(
            table.start_time(pid),
            Ok(None),
            "a reaped program reads as gone"
        );
    }

    #[test]
    fn a_queue_line_stays_held_while_its_process_runs_and_is_never_freed_by_proof() {
        let line = format!("ada run=r1 pid={WRAPPER} token=00000000000000ff\n");
        assert!(is_holder_line_of(&line, "ada run=r1"), "{line:?}");
        assert_eq!(HolderLine::parse(&line), None, "not a wrapper's line");
        let mut live = Fake::alive();
        live.starts.insert(WRAPPER, 5);
        assert_eq!(judge(&line, &live), Verdict::Live);
        assert_eq!(
            judge(&line, &Fake::alive()),
            Verdict::Service(WRAPPER),
            "a gone service process leaves the slot to the service's console"
        );
        assert!(
            !is_holder_line_of(&hold(false), "gone"),
            "a wrapper's line is not the queue's"
        );
        let lines = [line.as_str(), "other pid=1 token=x\n"];
        let (d, dirs) = held_slots(lines);
        assert_refused(&d, &dirs, lines, &Fake::alive());
        assert_eq!(
            records(&d),
            Vec::<String>::new(),
            "a service lock is never held-idle"
        );
        let shown = status(&dirs[0], &Fake::alive());
        assert!(shown.contains("held by the run service"), "{shown}");
        assert!(shown.contains("the service's console frees it"), "{shown}");
        assert!(!shown.contains(" (idle: "), "{shown}");
        assert!(!shown.contains("a person must free it"), "{shown}");
    }

    #[test]
    fn the_help_and_the_no_holder_text_name_the_temporary_file() {
        assert!(HELP.contains(HOLDER_TEMP), "{HELP}");
        assert!(HELP.contains("(not the run service's)"), "{HELP}");
        assert!(NO_HOLDER.contains(HOLDER_TEMP), "{NO_HOLDER}");
    }

    #[test]
    fn a_holder_that_holds_a_space_is_never_the_queues_own() {
        assert!(valid_name("ada x"), "a holder name may hold a space");
        let tail = " pid=7 token=00000000000000ff\n";
        for name in [
            "ada x run=r1",
            "ada run=r1 run=r2",
            "ada run=r",
            "ada run=rx",
        ] {
            let line = format!("{name}{tail}");
            assert!(!is_holder_line_of(&line, name), "{line:?}");
        }
        for name in ["ada run=r1", "me"] {
            let line = format!("{name}{tail}");
            assert!(is_holder_line_of(&line, name), "{line:?}");
        }
    }

    /// A run service line for `name`, as the service writes it.
    fn service_line(name: &str, pid: u32) -> String {
        format!("{name} pid={pid} token=00000000000000ff\n")
    }

    #[test]
    fn both_service_name_forms_parse_with_their_parts() {
        assert_eq!(
            QueueName::parse("ada run=r12"),
            Some(QueueName {
                holder: "ada",
                run: Some("12"),
                service: None
            })
        );
        let named = QueueName::parse("ada run=r12 svc=0a1b2c3d").unwrap();
        assert_eq!(
            named,
            QueueName {
                holder: "ada",
                run: Some("12"),
                service: Some(0x0a1b_2c3d)
            }
        );
        assert_eq!(named.run_number(), Some(12));
        assert_eq!(
            QueueName::parse("me"),
            Some(QueueName {
                holder: "me",
                run: None,
                service: None
            })
        );
        for name in ["ada run=r1", "ada run=r1 svc=0123abcd"] {
            let line = service_line(name, 7);
            assert!(is_holder_line_of(&line, name), "{line:?}");
        }
    }

    #[test]
    fn near_misses_of_the_service_id_form_are_refused() {
        for name in [
            "ada run=r1  svc=0123abcd",
            "ada run=r1 svc=0123abc",
            "ada run=r1 svc=0123abcde",
            "ada run=r1 svc=0123ABCD",
            "ada run=r1 svc=0123abcd svc=0123abcd",
            "ada run=r1 svc=0123abcd x",
            "ada run=r1 svc=0123abcd ",
            "ada svc=0123abcd run=r1",
            "ada run=r1 svc=",
            "ada run=r1 svc0123abcd",
            "ada run=r1 sv=0123abcd",
            "ada run=r svc=0123abcd",
            "ada run=rx svc=0123abcd",
            "ada x run=r1 svc=0123abcd",
        ] {
            assert_eq!(QueueName::parse(name), None, "{name:?}");
            let line = service_line(name, WRAPPER);
            assert!(!is_holder_line_of(&line, name), "{line:?}");
            assert!(
                matches!(judge(&line, &Fake::alive()), Verdict::Idle(_)),
                "{line:?} is another tool's line"
            );
        }
    }

    #[test]
    fn a_name_compares_whole_across_the_two_forms() {
        let plain = service_line("ada run=r1", 7);
        let named = service_line("ada run=r1 svc=0123abcd", 7);
        assert!(!is_holder_line_of(&named, "ada run=r1"), "{named:?}");
        assert!(
            !is_holder_line_of(&plain, "ada run=r1 svc=0123abcd"),
            "{plain:?}"
        );
        assert!(
            !is_holder_line_of(&named, "ada run=r1 svc=0123abce"),
            "{named:?}"
        );
        assert!(
            is_holder_line_of(&named, "ada run=r1 svc=0123abcd"),
            "{named:?}"
        );
    }

    #[test]
    fn a_service_line_with_its_id_gets_the_same_verdict_and_is_never_freed() {
        let old = service_line("ada run=r1", WRAPPER);
        let new = service_line("ada run=r1 svc=0123abcd", WRAPPER);
        let mut live = Fake::alive();
        live.starts.insert(WRAPPER, 5);
        for line in [&old, &new] {
            assert_eq!(judge(line, &live), Verdict::Live, "{line:?}");
            assert_eq!(
                judge(line, &Fake::alive()),
                Verdict::Service(WRAPPER),
                "{line:?}"
            );
        }
        let lines = [new.as_str(), old.as_str()];
        let (d, dirs) = held_slots(lines);
        assert_refused(&d, &dirs, lines, &Fake::alive());
        assert_eq!(
            records(&d),
            Vec::<String>::new(),
            "a service lock is never held-idle"
        );
        let shown = status(&dirs[0], &Fake::alive());
        assert!(shown.contains("held by the run service"), "{shown}");
        assert!(!shown.contains("a person must free it"), "{shown}");
    }

    #[test]
    fn a_take_syncs_its_folder_after_the_holder_file_then_the_root() {
        use std::sync::Mutex;
        static SYNCED: Mutex<Vec<(PathBuf, bool)>> = Mutex::new(Vec::new());
        fn recording_sync(dir: &Path) -> io::Result<()> {
            let holder = dir.join(HOLDER_FILE).is_file();
            SYNCED.lock().unwrap().push((dir.to_path_buf(), holder));
            sync_dir(dir)
        }
        let (d, dirs) = volume();
        let dir = &dirs[0];
        let ops = LockOps {
            sync_dir: recording_sync,
            ..LockOps::SYSTEM
        };
        let TakeOutcome::Taken(lock) = try_take(dir, "me", &ops) else {
            panic!("the lock was free");
        };
        assert_eq!(
            *SYNCED.lock().unwrap(),
            vec![(dir.clone(), true), (d.path().to_path_buf(), false)],
            "the folder once its holder file is in place, then the root"
        );
        assert_eq!(names_in(dir), vec![HOLDER_FILE.to_string()]);
        assert_eq!(
            fs::read_to_string(dir.join(HOLDER_FILE)).unwrap(),
            lock.line()
        );
        assert_eq!(lock.release(), Release::Released);
        assert!(!dir.exists());
    }

    /// A folder sync that fails for a lock folder and works for any other folder.
    fn refuse_lock_folder_sync(dir: &Path) -> io::Result<()> {
        if dir.extension().is_some_and(|e| e == "lock") {
            return Err(io::Error::other("made-up folder sync failure"));
        }
        sync_dir(dir)
    }

    /// A folder sync that fails for the lock root and works for a lock folder.
    fn refuse_root_sync(dir: &Path) -> io::Result<()> {
        if dir.extension().is_some_and(|e| e == "lock") {
            return sync_dir(dir);
        }
        Err(io::Error::other("made-up root sync failure"))
    }

    #[test]
    fn a_failed_sync_keeps_a_whole_lock() {
        let (d, dirs) = volume();
        let dir = &dirs[0];
        for sync in [
            refuse_lock_folder_sync as fn(&Path) -> io::Result<()>,
            refuse_root_sync,
        ] {
            let ops = LockOps {
                sync_dir: sync,
                remove_dir: refuse_remove_dir,
                ..LockOps::SYSTEM
            };
            let TakeOutcome::Taken(lock) = try_take(dir, "me", &ops) else {
                panic!("the lock was free");
            };
            assert_eq!(names_in(dir), vec![HOLDER_FILE.to_string()]);
            assert_eq!(
                fs::read_to_string(dir.join(HOLDER_FILE)).unwrap(),
                lock.line()
            );
            assert_eq!(lock.release(), Release::Released);
            assert_eq!(fs::read_dir(d.path()).unwrap().count(), 0, "nothing stands");
        }
    }

    #[test]
    fn a_release_whose_root_sync_fails_still_frees_the_slot() {
        let (d, dirs) = volume();
        let dir = &dirs[0];
        let TakeOutcome::Taken(lock) = try_take(dir, "me", &LockOps::SYSTEM) else {
            panic!("the lock was free");
        };
        let line = lock.line().to_string();
        let _ = lock.keep();
        assert_eq!(
            release_with(dir, &line, refuse_root_sync),
            Release::Released
        );
        assert!(!dir.exists());
        assert_eq!(fs::read_dir(d.path()).unwrap().count(), 0, "nothing stands");
    }

    /// One second, the step a timed wait's limit is tested at.
    const SECOND: Duration = Duration::from_secs(1);

    /// Sets the modified time of the holder file in `dir`.
    fn touch_holder(dir: &Path, time: SystemTime) {
        fs::File::options()
            .write(true)
            .open(dir.join(HOLDER_FILE))
            .unwrap()
            .set_modified(time)
            .unwrap();
    }

    /// Waits for a slot of `dirs` under `table` on a made-up clock that starts at `start`. At
    /// the n-th pause `step(n)` acts and gives the clock's new time. More than ten pauses fail the
    /// test, so a wait with no end cannot hang it. Returns the outcome and the number of pauses.
    fn timed_wait(
        dirs: &[PathBuf],
        table: &dyn ProcTable,
        start: SystemTime,
        mut step: impl FnMut(usize) -> SystemTime,
    ) -> (Outcome, usize) {
        let clock = std::cell::Cell::new(start);
        let mut pauses = 0;
        let mut pause_fn = || {
            pauses += 1;
            assert!(pauses <= 10, "the wait did not end");
            clock.set(step(pauses));
        };
        let pause: &mut dyn FnMut() = &mut pause_fn;
        let now = || clock.get();
        let limit = WaitLimit {
            now: &now,
            limit: STUCK_LIMIT,
        };
        let outcome = heavy_run_with(
            dirs,
            "me",
            Some(pause),
            limit,
            &sh("exit 0", &[]),
            table,
            Setup::default(),
        )
        .unwrap();
        (outcome, pauses)
    }

    /// The lines of a wait that gave up; any other outcome fails the test.
    fn gave_up(outcome: Outcome) -> Vec<String> {
        match outcome {
            Outcome::Stuck { lines } => lines,
            other => panic!("the wait did not give up: {other:?}"),
        }
    }

    /// Two holds a person must free: their processes are gone and their lines are not in this
    /// tool's current format.
    const IDLE_LINES: [&str; 2] = ["old pid=4000001 token=x\n", "old pid=4000002 token=y\n"];

    #[test]
    fn a_wait_on_holds_no_run_ends_goes_on_a_second_before_the_limit_and_gives_up_at_it() {
        let (d, dirs) = held_slots(IDLE_LINES);
        let t0 = SystemTime::now();
        for dir in &dirs {
            touch_holder(dir, t0);
        }
        let (outcome, pauses) = timed_wait(&dirs, &Fake::alive(), t0, |n| match n {
            1 => t0 + STUCK_LIMIT - SECOND,
            _ => t0 + STUCK_LIMIT,
        });
        assert_eq!(
            pauses, 2,
            "it went on a second before the limit and gave up at it"
        );
        let said = gave_up(outcome);
        assert_eq!(said.len(), 2, "{said:?}");
        for ((line, dir), holder) in said.iter().zip(&dirs).zip(IDLE_LINES) {
            for part in [
                format!(
                    "{} has stood 3600s held by {}",
                    dir.display(),
                    holder.trim_end()
                ),
                format!(
                    "the way out: a person must free it: remove {}, then the folder",
                    dir.join(HOLDER_FILE).display()
                ),
            ] {
                assert!(line.contains(&part), "{part:?} missing from {line}");
            }
        }
        for (dir, line) in dirs.iter().zip(IDLE_LINES) {
            assert_eq!(fs::read_to_string(dir.join(HOLDER_FILE)).unwrap(), line);
        }
        assert_eq!(
            records(&d).len(),
            2,
            "each hold's held-idle line is written once, as before"
        );
    }

    #[test]
    fn a_live_hold_beside_one_no_run_ends_keeps_the_wait_past_the_limit() {
        let lines = [IDLE_LINES[0], "other pid=1 token=y\n"];
        let (_d, dirs) = held_slots(lines);
        let t0 = SystemTime::now();
        for dir in &dirs {
            touch_holder(dir, t0);
        }
        let live = dirs[1].clone();
        let (outcome, pauses) = timed_wait(&dirs, &Fake::alive(), t0, |n| {
            if n == 3 {
                fs::remove_file(live.join(HOLDER_FILE)).unwrap();
                fs::remove_dir(&live).unwrap();
            }
            t0 + STUCK_LIMIT * u32::try_from(n.min(2)).unwrap()
        });
        assert_eq!(
            pauses, 3,
            "the wait went on past the limit until the live slot freed"
        );
        assert_eq!(
            outcome,
            Outcome::Ran {
                code: 0,
                release: Release::Released
            }
        );
        assert_eq!(
            fs::read_to_string(dirs[0].join(HOLDER_FILE)).unwrap(),
            lines[0]
        );
    }

    #[test]
    fn a_changed_line_starts_its_slots_clock_again() {
        let (_d, dirs) = held_slots(IDLE_LINES);
        let t0 = SystemTime::now();
        for dir in &dirs {
            touch_holder(dir, t0);
        }
        let first = dirs[0].clone();
        let changed = "old pid=4000003 token=z\n";
        let (outcome, pauses) = timed_wait(&dirs, &Fake::alive(), t0, |n| match n {
            1 => {
                let at = t0 + STUCK_LIMIT - SECOND;
                fs::write(first.join(HOLDER_FILE), changed).unwrap();
                touch_holder(&first, at);
                at
            }
            2 => t0 + STUCK_LIMIT,
            3 => t0 + STUCK_LIMIT * 2 - SECOND * 2,
            _ => t0 + STUCK_LIMIT * 2 - SECOND,
        });
        assert_eq!(
            pauses, 4,
            "the changed slot's hour counts from its change, not from the first line"
        );
        let said = gave_up(outcome);
        assert!(
            said[0].contains(&format!("has stood 3600s held by {}", changed.trim_end())),
            "{said:?}"
        );
        assert!(said[1].contains("has stood 7199s"), "{said:?}");
    }

    #[test]
    fn a_holder_file_time_in_the_future_counts_from_the_first_sighting() {
        let (_d, dirs) = held_slots(IDLE_LINES);
        let t0 = SystemTime::now();
        for dir in &dirs {
            touch_holder(dir, t0 + STUCK_LIMIT * 10);
        }
        let (outcome, pauses) = timed_wait(&dirs, &Fake::alive(), t0, |n| match n {
            1 => t0 + STUCK_LIMIT - SECOND,
            _ => t0 + STUCK_LIMIT,
        });
        assert_eq!(pauses, 2, "the hour counted from the first sighting");
        let said = gave_up(outcome);
        assert!(
            said.iter().all(|line| line.contains("has stood 3600s")),
            "{said:?}"
        );
    }

    #[test]
    fn a_folder_with_no_holder_file_counts_from_the_first_sighting() {
        let (_d, dirs) = volume();
        fs::create_dir(&dirs[0]).unwrap();
        held_by(&dirs[1], IDLE_LINES[1]);
        let t0 = SystemTime::now();
        touch_holder(&dirs[1], t0 - STUCK_LIMIT * 5);
        let (outcome, pauses) = timed_wait(&dirs, &Fake::alive(), t0, |n| match n {
            1 => t0 + STUCK_LIMIT - SECOND,
            _ => t0 + STUCK_LIMIT,
        });
        assert_eq!(
            pauses, 2,
            "the slot with no holder file kept the wait until its own hour passed"
        );
        let said = gave_up(outcome);
        for part in [
            "has stood 3600s held by no holder file",
            HOLDER_TEMP,
            "free-lock fable-heavy-1.lock attest",
        ] {
            assert!(said[0].contains(part), "{part:?} missing from {}", said[0]);
        }
        assert!(said[1].contains("has stood 21600s"), "{}", said[1]);
    }

    #[test]
    fn a_service_line_whose_process_is_gone_names_the_consoles_free_lock() {
        let lines = [
            service_line("ada run=r1", WRAPPER),
            service_line("bo run=r2 svc=0123abcd", PROGRAM),
        ];
        let lines = [lines[0].as_str(), lines[1].as_str()];
        let (d, dirs) = held_slots(lines);
        let t0 = SystemTime::now();
        // The lines are ten hours old: the hour still counts from the wait's first look, since
        // each service's run may still build.
        for dir in &dirs {
            touch_holder(dir, t0 - STUCK_LIMIT * 10);
        }
        let (outcome, pauses) = timed_wait(&dirs, &Fake::alive(), t0, |n| match n {
            1 => t0 + STUCK_LIMIT - SECOND,
            _ => t0 + STUCK_LIMIT,
        });
        assert_eq!(pauses, 2);
        let said = gave_up(outcome);
        for (line, slot) in said.iter().zip(LOCK_DIRS) {
            let way = format!("the way out: at the run service's console: free-lock {slot} attest");
            assert!(line.contains(&way), "{way:?} missing from {line}");
            assert!(!line.contains("a person must free it"), "{line}");
        }
        assert_eq!(
            records(&d),
            Vec::<String>::new(),
            "a service lock is never held-idle"
        );
    }

    #[test]
    fn without_wait_holds_past_the_limit_are_refused_as_before() {
        let (d, dirs) = held_slots(IDLE_LINES);
        for dir in &dirs {
            touch_holder(dir, SystemTime::now() - STUCK_LIMIT * 10);
        }
        assert_refused(&d, &dirs, IDLE_LINES, &Fake::alive());
    }

    /// A process table that reads as `inner` until `broken` is set, then fails every read.
    struct Flaky {
        inner: Fake,
        broken: std::cell::Cell<bool>,
    }

    impl ProcTable for Flaky {
        fn start_time(&self, pid: u32) -> Result<Option<u64>, String> {
            if self.broken.get() {
                return Err("made-up table error".to_owned());
            }
            self.inner.start_time(pid)
        }

        fn group_members(&self, pgid: u32) -> Result<Vec<u32>, String> {
            if self.broken.get() {
                return Err("made-up table error".to_owned());
            }
            self.inner.group_members(pgid)
        }
    }

    #[test]
    fn a_live_hold_seen_unsure_for_one_look_does_not_end_the_wait() {
        let lines = [IDLE_LINES[0], "other pid=1 token=y\n"];
        let (_d, dirs) = held_slots(lines);
        let t0 = SystemTime::now();
        for dir in &dirs {
            touch_holder(dir, t0 - STUCK_LIMIT * 10);
        }
        let table = Flaky {
            inner: Fake::alive(),
            broken: std::cell::Cell::new(false),
        };
        let live = dirs[1].clone();
        let (outcome, pauses) = timed_wait(&dirs, &table, t0, |n| {
            table.broken.set(n == 1);
            if n == 2 {
                fs::remove_file(live.join(HOLDER_FILE)).unwrap();
                fs::remove_dir(&live).unwrap();
            }
            t0 + SECOND * u32::try_from(n).unwrap()
        });
        assert_eq!(
            pauses, 2,
            "a slot seen in use is timed from when it turned stuck, not from its line's age"
        );
        assert!(
            matches!(outcome, Outcome::Ran { code: 0, .. }),
            "{outcome:?}"
        );
    }

    #[test]
    fn holds_no_run_ends_whose_lines_are_past_the_limit_give_up_at_the_first_look() {
        let (_d, dirs) = held_slots(IDLE_LINES);
        let t0 = SystemTime::now();
        for dir in &dirs {
            touch_holder(dir, t0 - STUCK_LIMIT);
        }
        let (outcome, pauses) = timed_wait(&dirs, &Fake::alive(), t0, |_| t0);
        assert_eq!(pauses, 0, "the lines' age counts on the wait's first look");
        let said = gave_up(outcome);
        assert!(
            said.iter().all(|line| line.contains("has stood 3600s")),
            "{said:?}"
        );
    }

    /// Ten hours, a holder file's age far past the limit.
    const TEN_HOURS: Duration = Duration::from_secs(36_000);

    #[test]
    fn a_hold_whose_work_may_still_run_counts_from_the_first_look_not_its_files_age() {
        let no_wrapper_start = HolderLine {
            name: "busy".to_owned(),
            wrapper: 1,
            wrapper_start: None,
            token: 0xdef,
            program: None,
        }
        .to_string();
        let no_program_start = HolderLine {
            name: "busy".to_owned(),
            wrapper: WRAPPER,
            wrapper_start: Some(5),
            token: 0xdef,
            program: Some(Program {
                pid: 2,
                start: None,
                pgid: 2,
            }),
        }
        .to_string();
        for line in [no_wrapper_start, no_program_start] {
            assert!(
                matches!(judge(&line, &Fake::alive()), Verdict::Unsure(_)),
                "{line:?}"
            );
            let (_d, dirs) = held_slots([line.as_str(), IDLE_LINES[1]]);
            let t0 = SystemTime::now();
            for dir in &dirs {
                touch_holder(dir, t0 - TEN_HOURS);
            }
            let (outcome, pauses) = timed_wait(&dirs, &Fake::alive(), t0, |n| match n {
                1 => t0 + STUCK_LIMIT - SECOND,
                _ => t0 + STUCK_LIMIT,
            });
            assert_eq!(
                pauses, 2,
                "{line:?} kept the wait a full limit from its first look"
            );
            let said = gave_up(outcome);
            for part in [
                "has stood 3600s".to_owned(),
                format!(
                    "the way out: a person must free it: check that its work ended, then \
                     remove {}",
                    dirs[0].join(HOLDER_FILE).display()
                ),
            ] {
                assert!(said[0].contains(&part), "{part:?} missing from {}", said[0]);
            }
            assert!(said[1].contains("has stood 39600s"), "{}", said[1]);
        }
    }

    /// A process table that reads as [`Fake::alive`] until `ended` is set, then with pid 1 gone.
    struct Ending {
        inner: Fake,
        ended: std::cell::Cell<bool>,
    }

    impl ProcTable for Ending {
        fn start_time(&self, pid: u32) -> Result<Option<u64>, String> {
            if self.ended.get() && pid == 1 {
                return Ok(None);
            }
            self.inner.start_time(pid)
        }

        fn group_members(&self, pgid: u32) -> Result<Vec<u32>, String> {
            self.inner.group_members(pgid)
        }
    }

    #[test]
    fn a_slot_seen_in_use_that_turns_stuck_counts_from_that_change_not_its_files_age() {
        let lines = [IDLE_LINES[0], "other pid=1 token=y\n"];
        let (_d, dirs) = held_slots(lines);
        let t0 = SystemTime::now();
        for dir in &dirs {
            touch_holder(dir, t0 - TEN_HOURS);
        }
        let table = Ending {
            inner: Fake::alive(),
            ended: std::cell::Cell::new(false),
        };
        let (outcome, pauses) = timed_wait(&dirs, &table, t0, |n| {
            table.ended.set(true);
            match n {
                1 => t0 + SECOND,
                2 => t0 + STUCK_LIMIT,
                _ => t0 + STUCK_LIMIT + SECOND,
            }
        });
        assert_eq!(
            pauses, 3,
            "the slot seen in use kept the wait a full limit from when it turned stuck"
        );
        let said = gave_up(outcome);
        assert!(said[0].contains("has stood 39601s"), "{}", said[0]);
        assert!(
            said[1].contains(&format!("has stood 3600s held by {}", lines[1].trim_end())),
            "{}",
            said[1]
        );
    }

    #[test]
    fn a_file_where_a_lock_folder_would_be_gives_up_after_the_limit_with_its_way_out() {
        let (_d, dirs) = volume();
        fs::write(&dirs[0], "not a folder\n").unwrap();
        held_by(&dirs[1], IDLE_LINES[1]);
        let t0 = SystemTime::now();
        touch_holder(&dirs[1], t0 - TEN_HOURS);
        let (outcome, pauses) = timed_wait(&dirs, &Fake::alive(), t0, |n| match n {
            1 => t0 + STUCK_LIMIT - SECOND,
            _ => t0 + STUCK_LIMIT,
        });
        assert_eq!(
            pauses, 2,
            "the file kept the wait a full limit from the first look"
        );
        let said = gave_up(outcome);
        for part in [
            format!("has stood 3600s held by an unreadable lock ({NOT_A_FOLDER})"),
            format!("the way out: a person must check {}", dirs[0].display()),
        ] {
            assert!(said[0].contains(&part), "{part:?} missing from {}", said[0]);
        }
        assert_eq!(fs::read_to_string(&dirs[0]).unwrap(), "not a folder\n");
    }

    #[test]
    fn an_ended_hold_that_cannot_be_freed_gives_up_after_the_limit_with_its_way_out() {
        let line = hold(true);
        let (_d, dirs) = held_slots([line.as_str(), IDLE_LINES[1]]);
        fs::write(dirs[0].join("holder.tmp-1"), "left by a killed run\n").unwrap();
        let t0 = SystemTime::now();
        for dir in &dirs {
            touch_holder(dir, t0 - TEN_HOURS);
        }
        let (outcome, pauses) = timed_wait(&dirs, &Fake::alive(), t0, |n| match n {
            1 => t0 + STUCK_LIMIT - SECOND,
            _ => t0 + STUCK_LIMIT,
        });
        assert_eq!(
            pauses, 2,
            "the failed free kept the wait a full limit from the first look"
        );
        let said = gave_up(outcome);
        for part in [
            "has stood 3600s".to_owned(),
            " (ended, but not freed: ".to_owned(),
            format!(
                "the way out: a person must free it: {} also holds holder.tmp-1",
                dirs[0].display()
            ),
        ] {
            assert!(said[0].contains(&part), "{part:?} missing from {}", said[0]);
        }
        assert_eq!(fs::read_to_string(dirs[0].join(HOLDER_FILE)).unwrap(), line);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn run_ends_a_wait_that_gave_up_with_exit_code_69() {
        let (d, dirs) = held_slots(IDLE_LINES);
        for dir in &dirs {
            touch_holder(dir, SystemTime::now() - TEN_HOURS);
        }
        let checkout = checkout_with(&declaring(d.path()));
        let marker = d.path().join("ran");
        let mut args = Vec::from(["--holder", "me", "--wait", "--"].map(str::to_owned));
        args.extend(sh(r#"touch "$1""#, &[&marker]));
        // Every slot stood past the limit before the first look, so the wait gives up at once;
        // a wait that never gives up fails this test at the deadline instead of hanging it.
        let (ended, end) = mpsc::channel();
        let root = checkout.path().to_path_buf();
        thread::spawn(move || ended.send(run(&root, &args).unwrap()));
        let code = end
            .recv_timeout(Duration::from_secs(60))
            .expect("run returned a code within the deadline, with no error or panic");
        assert_eq!(code, STUCK);
        assert!(!marker.exists(), "nothing ran");
        for (dir, line) in dirs.iter().zip(IDLE_LINES) {
            assert_eq!(fs::read_to_string(dir.join(HOLDER_FILE)).unwrap(), line);
        }
    }

    /// Only a line that names no process times its hold from its holder file. Each reason is
    /// placed by a match with no wildcard, so a new one must be placed here too.
    #[test]
    fn only_a_line_that_names_no_process_times_its_hold_from_its_file() {
        let doubts = [
            Doubt::NoProcess,
            Doubt::TableUnread("made-up error".to_owned()),
            Doubt::NoWrapperStart(1),
            Doubt::NoProgram(1),
            Doubt::OtherGroup { pgid: 2, pid: 1 },
            Doubt::NoProgramStart(1),
            Doubt::NoHolderFile,
            Doubt::UnreadableHolder,
        ];
        for doubt in doubts {
            let file_time = match &doubt {
                Doubt::NoProcess => true,
                Doubt::TableUnread(_)
                | Doubt::NoWrapperStart(_)
                | Doubt::NoProgram(_)
                | Doubt::OtherGroup { .. }
                | Doubt::NoProgramStart(_)
                | Doubt::NoHolderFile
                | Doubt::UnreadableHolder => false,
            };
            assert_eq!(doubt.file_time_counts(), file_time, "{doubt:?}");
        }
    }

    #[test]
    fn the_help_says_which_slots_count_from_the_first_sight_and_whose_69_it_is() {
        assert_eq!(
            crate::heavy_queue::config::DEFAULT_WAITING_LIMIT_SECS,
            STUCK_LIMIT.as_secs()
        );
        for part in [
            "from the wait's first sight of it alone",
            "a process table that could not be read",
            "a line with no start time for its wrapper",
            "Any error\nfrom the process table counts so",
            "So 69 and 75 can also be the program's own",
        ] {
            assert!(HELP.contains(part), "{part:?} missing from the help");
        }
    }

    #[test]
    fn the_help_names_the_waits_limit_its_exit_code_and_the_way_out() {
        assert_eq!(STUCK, 69);
        assert_ne!(STUCK, REFUSED, "a stuck wait is not a busy refusal");
        assert_eq!(STUCK_LIMIT, Duration::from_secs(3600));
        for part in [
            "exit code 69",
            "one hour (3600 seconds)",
            "remove\n<lock>/holder",
            "free-lock <folder name> attest at the service's console",
        ] {
            assert!(HELP.contains(part), "{part:?} missing from the help");
        }
    }
}
