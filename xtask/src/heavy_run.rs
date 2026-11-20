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
//! folder is the atomic step: it fails when the folder exists.
//!
//! Two checkouts whose files name different folders do not exclude each other. That is a wrong
//! machine setting, which the printed lock path shows; the tool cannot detect it alone.
//!
//! The ownership promise is cooperative. It holds among participants that never remove or
//! replace a lock they do not hold. Under that assumption the tool removes only its own lock: it
//! removes a lock only while its holder file still reads the line this run wrote. It is no
//! guarantee against a process that rewrites a held lock between that read and the removal.

use std::collections::hash_map::RandomState;
use std::fs;
use std::hash::BuildHasher;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, bail};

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

/// How long `--wait` sleeps between two tries.
const POLL: Duration = Duration::from_secs(1);

/// The exit code of a run refused because another holder has the lock (sysexits' `EX_TEMPFAIL`,
/// "try again later"), so a caller can tell it from the program's own failure.
pub const REFUSED: i32 = 75;

pub const USAGE: &str =
    "usage: cargo xtask heavy-run --holder <name> [--wait] -- <program> [args...]
       cargo xtask heavy-run --status";

const HELP: &str = "\
Runs one heavy command under a builders' turn lock beside the gate.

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

  --holder <name>  who takes the turn; holder gets one line: the name, this process id and a
                   unique token
  --wait           wait for a free slot instead of refusing; each slot's holder is printed once
  --status         print whether each slot is held and by whom; exits 0 and changes nothing

Without --wait, two held slots refuse the run with exit code 75 and print each holder. The
program inherits stdin, stdout, stderr and the environment. The exit code is the program's
own; a program killed by a signal gives 128 plus the signal number.

The slot this run took is released when the program ends, fails or cannot start, and only
while its holder still reads the line this run wrote. The other slot is never touched.
Otherwise nothing is removed and a warning names what holder reads. If the program started
but its end could not be observed, the lock is kept and the error names the process id:
remove the lock by hand once that process is gone.

Ownership is cooperative. Among participants that never remove or replace a lock they do not
hold, this tool removes only its own lock. It is no guarantee against a process that rewrites
a held lock. A stale lock, left when its holder died by a signal it could not catch (Ctrl-C,
kill, a closed terminal), is removed by a person or by its owner: remove <lock>/holder, then
the folder.";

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
            println!("{}", statuses(&dirs));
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
            Ok(
                match heavy_run(&dirs, &holder, wait.then_some(pause), &command)? {
                    Outcome::Ran { code, .. } => code,
                    Outcome::Refused { .. } => REFUSED,
                },
            )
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
                Some(name) if valid_name(name) => holder = Some(name.clone()),
                _ => bail!(
                    "--holder needs a name: one line, not empty, not starting with `-`\n{USAGE}"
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
        }
    }
}

/// The held lock. Dropping it releases it, so a panic while the program runs still frees the
/// turn; [`Lock::release`] does the same and says what happened; [`Lock::keep`] disarms it.
#[must_use = "the lock is released when the guard drops"]
pub struct Lock {
    dir: PathBuf,
    line: String,
    /// Set once the guard has nothing left to do on drop: released, or kept on purpose.
    done: bool,
}

impl Lock {
    /// The exact line this lock's holder file was written with, so a caller that keeps the lock
    /// can later free it by that line.
    pub fn line(&self) -> &str {
        &self.line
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
    match fs::remove_dir(dir) {
        Ok(()) => Release::Released,
        Err(e) => Release::Failed(format!("removing {}: {e}", dir.display())),
    }
}

/// A token no other run writes: a hash of a per-process count under std's `RandomState`, whose
/// keys the operating system's randomness seeds. It needs no clock.
fn token() -> u64 {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    RandomState::new().hash_one(COUNT.fetch_add(1, Ordering::Relaxed))
}

/// Takes the lock at `dir` for `name`, or `None` when the folder already exists.
pub fn take(dir: &Path, name: &str) -> Result<Option<Lock>> {
    match fs::create_dir(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::AlreadyExists => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("creating the lock {}", dir.display())),
    }
    let line = format!("{name} pid={} token={:016x}\n", std::process::id(), token());
    let holder = dir.join(HOLDER_FILE);
    if let Err(e) = fs::write(&holder, &line) {
        // This process made the folder one step earlier and holds nothing of ours in it yet.
        // Under the cooperative assumption no one else writes into a lock they do not hold, so
        // an empty folder is still ours to remove. `remove_dir` fails on a non-empty folder:
        // a part-written holder file or anything else inside leaves the folder in place.
        let left = match fs::remove_dir(dir) {
            Ok(()) => String::new(),
            Err(r) => format!("; the lock {} was left in place: {r}", dir.display()),
        };
        return Err(e).with_context(|| format!("writing {}{left}", holder.display()));
    }
    Ok(Some(Lock {
        dir: dir.to_path_buf(),
        line,
        done: false,
    }))
}

/// Who holds the lock at `dir`, as its holder file says.
pub fn holder(dir: &Path) -> String {
    match fs::read_to_string(dir.join(HOLDER_FILE)) {
        Ok(text) if text.trim().is_empty() => "an empty holder file".to_owned(),
        Ok(text) => text.trim().to_owned(),
        Err(e) if e.kind() == ErrorKind::NotFound => "no holder file".to_owned(),
        Err(e) => format!("an unreadable holder file ({e})"),
    }
}

/// One line on whether the lock at `dir` is held and by whom. It reads only.
pub fn status(dir: &Path) -> String {
    match fs::symlink_metadata(dir) {
        Ok(_) => format!("held: {} by {}", dir.display(), holder(dir)),
        Err(e) if e.kind() == ErrorKind::NotFound => format!("free: {}", dir.display()),
        Err(e) => format!("unknown: {}: {e}", dir.display()),
    }
}

/// One [`status`] line per slot, in slot order. It reads only.
pub fn statuses(dirs: &[PathBuf]) -> String {
    dirs.iter()
        .map(|dir| status(dir))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Takes the first free slot of `dirs`, in order, for `name`, or `None` when every slot is held.
/// Each try is [`take`]'s atomic folder creation, so two runs never take the same slot.
pub fn take_any(dirs: &[PathBuf], name: &str) -> Result<Option<Lock>> {
    for dir in dirs {
        if let Some(lock) = take(dir, name)? {
            return Ok(Some(lock));
        }
    }
    Ok(None)
}

/// Runs `command` (a program and its arguments) while holding one slot of `dirs` for `name`.
///
/// The first free slot in order is taken. When every slot is held the run is refused, or with
/// `wait` calls it between tries until a slot is free and takes whichever frees first; each
/// slot's holder is printed once. Only the slot taken is released, after the program ends or
/// fails to start. When the program started but its end cannot be observed, the slot is kept
/// and the error names the program's process id.
pub fn heavy_run(
    dirs: &[PathBuf],
    name: &str,
    mut wait: Option<&mut dyn FnMut()>,
    command: &[String],
) -> Result<Outcome> {
    let [program, args @ ..] = command else {
        bail!("no program to run\n{USAGE}");
    };
    if dirs.is_empty() {
        bail!("no lock slot to take");
    }
    let mut told = false;
    let lock = loop {
        if let Some(lock) = take_any(dirs, name)? {
            break lock;
        }
        let holders: Vec<String> = dirs.iter().map(|dir| holder(dir)).collect();
        let Some(pause) = wait.as_deref_mut() else {
            for (dir, holder) in dirs.iter().zip(&holders) {
                eprintln!("heavy-run: refused: {} is held by {holder}", dir.display());
            }
            return Ok(Outcome::Refused { holders });
        };
        if !told {
            for (dir, holder) in dirs.iter().zip(&holders) {
                eprintln!("heavy-run: waiting: {} is held by {holder}", dir.display());
            }
            told = true;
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
    let mut child = match Command::new(program).args(args).spawn() {
        Ok(child) => child,
        Err(e) => {
            if let Some(w) = lock.release().warning(dir) {
                eprintln!("{w}");
            }
            return Err(e).with_context(|| format!("could not start `{program}`"));
        }
    };
    let status = match child.wait() {
        Ok(status) => status,
        Err(e) => return Err(end_unobserved(lock, program, child.id(), e)),
    };
    let release = lock.release();
    if let Some(w) = release.warning(dir) {
        eprintln!("{w}");
    }
    Ok(Outcome::Ran {
        code: exit_code(status),
        release,
    })
}

/// The program started as process `pid`, but waiting for it failed with `err`. It may still
/// run, so the lock is kept and its guard disarmed; a person removes the lock once `pid` is gone.
fn end_unobserved(lock: Lock, program: &str, pid: u32, err: std::io::Error) -> anyhow::Error {
    let dir = lock.keep();
    anyhow::Error::new(err).context(format!(
        "`{program}` was started as process {pid}, but its end could not be observed; the lock \
         {} is kept: remove it by hand once process {pid} is gone",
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

    use std::sync::mpsc;
    use std::thread;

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
            line.starts_with(&format!("me pid={} token=", std::process::id())),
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
        let outcome = heavy_run(&dirs, "me", None, &sh("exit 0", &[])).unwrap();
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
        let outcome = heavy_run(&dirs, "me", None, &sh(r#"touch "$1""#, &[&marker])).unwrap();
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
        let outcome = heavy_run(&dirs, "me", None, &sh("exit 3", &[])).unwrap();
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
        let script = r#"printf 'someone else\n' > "$1/holder""#;
        let outcome = heavy_run(&dirs, "me", None, &sh(script, &[dir])).unwrap();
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
        let err = heavy_run(&dirs, "me", None, &[missing]).unwrap_err();
        assert!(format!("{err:#}").contains("could not start"), "{err:#}");
        assert!(!dirs[0].exists(), "the lock is released");
    }

    #[test]
    fn an_unobserved_end_keeps_the_lock_and_names_the_process() {
        let (_d, dirs) = volume();
        let dir = &dirs[0];
        let lock = take(dir, "me").unwrap().expect("the lock was free");
        let wait_error = std::io::Error::other("made-up wait error");
        let err = end_unobserved(lock, "prog", 4242, wait_error);
        let text = format!("{err:#}");
        for part in [
            "`prog` was started as process 4242",
            "its end could not be observed",
            "is kept",
            "once process 4242 is gone",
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
        assert_eq!(status(dir), format!("free: {}", dir.display()));
        fs::create_dir(dir).unwrap();
        assert_eq!(
            status(dir),
            format!("held: {} by no holder file", dir.display())
        );
        fs::write(dir.join(HOLDER_FILE), "other pid=1 token=x\n").unwrap();
        assert_eq!(
            status(dir),
            format!("held: {} by other pid=1 token=x", dir.display())
        );
        assert!(dir.join(HOLDER_FILE).is_file(), "status removed nothing");
    }

    #[test]
    fn statuses_name_every_slot_in_order_and_remove_nothing() {
        let (_d, dirs) = volume();
        assert_eq!(
            statuses(&dirs),
            format!("free: {}\nfree: {}", dirs[0].display(), dirs[1].display())
        );
        held_by(&dirs[1], "other pid=2 token=y\n");
        assert_eq!(
            statuses(&dirs),
            format!(
                "free: {}\nheld: {} by other pid=2 token=y",
                dirs[0].display(),
                dirs[1].display()
            )
        );
        held_by(&dirs[0], "other pid=1 token=x\n");
        assert_eq!(
            statuses(&dirs),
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
        let outcome = heavy_run(&dirs, "me", Some(pause), &sh(script, &[dir, &marker])).unwrap();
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
    }
}
