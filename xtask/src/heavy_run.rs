//! The builders' turn beside the gate: one heavy run at a time, under one lock folder.
//!
//! The lock is the folder [`LOCK_DIR`] beside this checkout's build folder, the same place the
//! gate's e2e mark lives, with the file [`HOLDER_FILE`] inside. A hand-made lock with those names
//! excludes this tool and the other way round. Creating the folder is the atomic step: it fails
//! when the folder exists. The tool removes only a lock whose holder file still reads the line
//! it wrote, so a run never releases a turn another session holds.

use std::collections::hash_map::RandomState;
use std::fs;
use std::hash::BuildHasher;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::gate_checkout;

/// The lock folder's name in the build volume; hand-made locks use the same name.
pub const LOCK_DIR: &str = "fable-heavy-1.lock";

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
Runs one heavy command under the builders' turn lock beside the gate.

The lock is the folder fable-heavy-1.lock in the folder that holds this checkout's build
folder, with the file holder inside. A lock made by hand with those names counts the same.

  --holder <name>  who takes the turn; holder gets one line: the name, this process id and a
                   unique token
  --wait           wait for the turn instead of refusing; the current holder is printed once
  --status         print whether the lock is held and by whom; exits 0 and changes nothing

Without --wait, a held lock refuses the run with exit code 75 and prints its holder. The
program inherits stdin, stdout, stderr and the environment. The exit code is the program's
own; a program killed by a signal gives 128 plus the signal number.

The lock is released when the program ends, fails or cannot start, and only while holder
still reads the line this run wrote. Otherwise nothing is removed and a warning names what
holder reads. This tool never breaks a lock it does not own. A stale lock, left when its
holder died by a signal it could not catch (Ctrl-C, kill, a closed terminal), is removed by a
person or by its owner: remove <lock>/holder, then the folder.";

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
            println!("{}", status(&lock_dir(root)?));
            Ok(0)
        }
        Cmd::Run {
            holder,
            wait,
            command,
        } => {
            let dir = lock_dir(root)?;
            let mut sleep = || std::thread::sleep(POLL);
            let pause: &mut dyn FnMut() = &mut sleep;
            Ok(
                match heavy_run(&dir, &holder, wait.then_some(pause), &command)? {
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
fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && !name.starts_with('-') && !name.contains(['\n', '\r'])
}

/// The lock folder beside this checkout's build folder, found the way the gate finds the place
/// of its e2e mark: `CARGO_TARGET_DIR`, else the checkout's own cargo build config.
fn lock_dir(root: &Path) -> Result<PathBuf> {
    let env = std::env::var_os("CARGO_TARGET_DIR");
    let target = gate_checkout::target_dir(root, env.as_deref()).with_context(|| {
        format!(
            "{} names no build folder (no CARGO_TARGET_DIR and no target-dir in \
             .hylla/cargo-build.toml), so there is no build volume to hold the lock",
            root.display()
        )
    })?;
    let volume = target
        .parent()
        .with_context(|| format!("the build folder {} has no parent", target.display()))?;
    Ok(volume.join(LOCK_DIR))
}

/// How a run under the lock ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The program ran (with the lock held) and ended with `code`.
    Ran { code: i32, release: Release },
    /// Another holder had the lock and no wait was asked: nothing ran.
    Refused { holder: String },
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
/// turn; [`Lock::release`] does the same and says what happened.
#[must_use = "the lock is released when the guard drops"]
pub struct Lock {
    dir: PathBuf,
    line: String,
    released: bool,
}

impl Lock {
    /// Removes the holder file and the folder, only when the file still reads this lock's line.
    pub fn release(mut self) -> Release {
        self.released = true;
        release(&self.dir, &self.line)
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        if !self.released
            && let Some(w) = release(&self.dir, &self.line).warning(&self.dir)
        {
            eprintln!("{w}");
        }
    }
}

fn release(dir: &Path, line: &str) -> Release {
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
fn take(dir: &Path, name: &str) -> Result<Option<Lock>> {
    match fs::create_dir(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::AlreadyExists => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("creating the lock {}", dir.display())),
    }
    let line = format!("{name} pid={} token={:016x}\n", std::process::id(), token());
    let holder = dir.join(HOLDER_FILE);
    if let Err(e) = fs::write(&holder, &line) {
        // The folder was made just now by this run, so removing it frees no one else's turn.
        let _ = fs::remove_file(&holder);
        let _ = fs::remove_dir(dir);
        return Err(e).with_context(|| format!("writing {}", holder.display()));
    }
    Ok(Some(Lock {
        dir: dir.to_path_buf(),
        line,
        released: false,
    }))
}

/// Who holds the lock at `dir`, as its holder file says.
fn holder(dir: &Path) -> String {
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

/// Runs `command` (a program and its arguments) while holding the lock at `dir` for `name`.
///
/// A held lock refuses the run, or with `wait` calls it between tries until the lock is free;
/// the holder is printed once. The lock is released after the program ends or fails to start.
pub fn heavy_run(
    dir: &Path,
    name: &str,
    mut wait: Option<&mut dyn FnMut()>,
    command: &[String],
) -> Result<Outcome> {
    let [program, args @ ..] = command else {
        bail!("no program to run\n{USAGE}");
    };
    let mut told = false;
    let lock = loop {
        if let Some(lock) = take(dir, name)? {
            break lock;
        }
        let holder = holder(dir);
        let Some(pause) = wait.as_deref_mut() else {
            eprintln!("heavy-run: refused: {} is held by {holder}", dir.display());
            return Ok(Outcome::Refused { holder });
        };
        if !told {
            eprintln!("heavy-run: waiting: {} is held by {holder}", dir.display());
            told = true;
        }
        pause();
    };
    eprintln!(
        "heavy-run: {} taken: {}",
        dir.display(),
        lock.line.trim_end()
    );
    let status = Command::new(program).args(args).status();
    let release = lock.release();
    if let Some(w) = release.warning(dir) {
        eprintln!("{w}");
    }
    let status = status.with_context(|| format!("could not start `{program}`"))?;
    Ok(Outcome::Ran {
        code: exit_code(status),
        release,
    })
}

/// The program's exit code; a death by signal gives 128 plus its number, as a shell reports it.
fn exit_code(status: ExitStatus) -> i32 {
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

    /// A temporary folder and the lock path inside it, not yet made.
    fn volume() -> (tempfile::TempDir, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join(LOCK_DIR);
        (d, dir)
    }

    /// A lock another session holds, made by hand.
    fn held_by(dir: &Path, line: &str) {
        fs::create_dir(dir).unwrap();
        fs::write(dir.join(HOLDER_FILE), line).unwrap();
    }

    #[test]
    fn a_free_lock_is_taken_named_and_released_after_the_program() {
        let (d, dir) = volume();
        let seen = d.path().join("seen");
        let outcome = heavy_run(
            &dir,
            "me",
            None,
            &sh(r#"cat "$1/holder" > "$2""#, &[&dir, &seen]),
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
    }

    #[test]
    fn a_lock_another_holds_refuses_the_run_and_stays_untouched() {
        let (d, dir) = volume();
        held_by(&dir, "other pid=1 token=x\n");
        let marker = d.path().join("ran");
        let outcome = heavy_run(&dir, "me", None, &sh(r#"touch "$1""#, &[&marker])).unwrap();
        assert_eq!(
            outcome,
            Outcome::Refused {
                holder: "other pid=1 token=x".into()
            }
        );
        assert!(!marker.exists(), "the program never ran");
        assert_eq!(
            fs::read_to_string(dir.join(HOLDER_FILE)).unwrap(),
            "other pid=1 token=x\n"
        );
        assert_eq!(
            fs::read_dir(&dir).unwrap().count(),
            1,
            "only the holder file"
        );
    }

    #[test]
    fn a_failing_program_gives_its_code_and_the_lock_is_released() {
        let (_d, dir) = volume();
        let outcome = heavy_run(&dir, "me", None, &sh("exit 3", &[])).unwrap();
        assert_eq!(
            outcome,
            Outcome::Ran {
                code: 3,
                release: Release::Released
            }
        );
        assert!(!dir.exists());
    }

    #[test]
    fn a_holder_rewritten_by_someone_else_is_left_in_place_and_reported() {
        let (_d, dir) = volume();
        let script = r#"printf 'someone else\n' > "$1/holder""#;
        let outcome = heavy_run(&dir, "me", None, &sh(script, &[&dir])).unwrap();
        let release = Release::NotOurs("someone else\n".into());
        let warning = release.warning(&dir).unwrap();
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
        let (d, dir) = volume();
        let missing = d.path().join("no-such-program").display().to_string();
        let err = heavy_run(&dir, "me", None, &[missing]).unwrap_err();
        assert!(format!("{err:#}").contains("could not start"), "{err:#}");
        assert!(!dir.exists(), "the lock is released");
    }

    #[test]
    fn status_names_a_free_and_a_held_lock_and_removes_nothing() {
        let (_d, dir) = volume();
        assert_eq!(status(&dir), format!("free: {}", dir.display()));
        fs::create_dir(&dir).unwrap();
        assert_eq!(
            status(&dir),
            format!("held: {} by no holder file", dir.display())
        );
        fs::write(dir.join(HOLDER_FILE), "other pid=1 token=x\n").unwrap();
        assert_eq!(
            status(&dir),
            format!("held: {} by other pid=1 token=x", dir.display())
        );
        assert!(dir.join(HOLDER_FILE).is_file(), "status removed nothing");
    }

    /// The pause tells a helper thread the lock was seen held; the helper then frees it the way
    /// a person would. The wait has no timing to miss: it tries until the folder is gone.
    #[test]
    fn wait_takes_the_lock_once_its_holder_frees_it() {
        let (d, dir) = volume();
        held_by(&dir, "other\n");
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
        let outcome = heavy_run(&dir, "me", Some(pause), &sh(r#"touch "$1""#, &[&marker])).unwrap();
        helper.join().unwrap();
        assert!(pauses >= 1, "the run waited");
        assert_eq!(
            outcome,
            Outcome::Ran {
                code: 0,
                release: Release::Released
            }
        );
        assert!(marker.exists(), "the program ran once the lock was free");
        assert!(!dir.exists());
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
