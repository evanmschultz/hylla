//! What a new terminal window's environment holds, for a process started without it.
//!
//! An app opened from Finder, the Dock or Spotlight holds launchd's environment, and a server an
//! agent harness starts holds whatever that harness passed on. Neither has what a person's shell
//! startup files export, so a declared variable missing from this process is read from a shell
//! started the way a terminal starts one, asking it for the declared names and no others. No value
//! is ever logged or placed in an error.

use std::collections::HashMap;
use std::process::Command;

use crate::ConfigError;
use crate::providers::{EnvVarName, resolve_secret_from_env};

/// Printed around what the shell is asked for, each between NULs. Neither can be a variable,
/// which holds an `=`, so what the user's startup files print before or after is never read as
/// one.
const ENV_BEGIN: &[u8] = b"\0HYLLA-ENV-BEGIN\0";
const ENV_END: &[u8] = b"\0HYLLA-ENV-END\0";

/// Prints the whole environment.
pub const PRINT_ENV: &str = "/usr/bin/env -0";

/// How long a shell may take to answer. Startup files that wait on something must not hang
/// whoever asked. A caller that bounds a longer wait adds it in.
pub const CAPTURE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// The places looked, as a refusal names them.
#[cfg(unix)]
const LOOKED_IN_BOTH: &str =
    "this process's environment and a new terminal's (an interactive login shell)";
#[cfg(unix)]
const LOOKED_IN_UNREAD_SHELL: &str =
    "this process's environment, and a new terminal's environment could not be read";
#[cfg(unix)]
const LOOKED_IN_SHELL_TIMED_OUT: &str =
    "this process's environment, and a new terminal did not answer within 10 seconds";
#[cfg(unix)]
const LOOKED_IN_SHELL_NOT_STARTED: &str =
    "this process's environment, and the login shell could not be started";
#[cfg(unix)]
const LOOKED_IN_NO_SHELL: &str =
    "this process's environment, and no login shell is known here (`SHELL` is unset)";
#[cfg(not(unix))]
const LOOKED_IN_BOTH: &str = "this process's environment";
/// The terminal worker did not deliver an answer.
pub const LOOKED_IN_WORKER_FAILED: &str =
    "this process's environment, and the terminal read worker did not finish";
/// The first terminal read exceeded the caller's wait bound.
pub const LOOKED_IN_WORKER_TIMED_OUT: &str =
    "this process's environment, and the terminal read worker did not answer in time";
/// The place looked when no terminal may be asked.
pub const LOOKED_IN_THIS_PROCESS: &str = "this process's environment";

/// `shell`, started the way a macOS terminal starts it and told to run `body` between the
/// markers.
#[must_use]
pub fn terminal_shell(shell: &str, body: &str) -> Command {
    let mut cmd = Command::new(shell);
    // Interactive AND login, as Terminal, iTerm2 and Ghostty start it: zsh then reads
    // `~/.zprofile` and `~/.zshrc`, bash `~/.bash_profile`. A login shell that is not interactive
    // skips `~/.zshrc`, where most zsh users set PATH, and reports a PATH no terminal has.
    cmd.args([
        "-i",
        "-l",
        "-c",
        &format!(
            "/usr/bin/printf '\\000%s\\000' HYLLA-ENV-BEGIN; {body}; \
             /usr/bin/printf '\\000%s\\000' HYLLA-ENV-END"
        ),
    ]);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        // SAFETY: `setsid` is async-signal-safe and changes only the child about to start. In a
        // session of its own the shell has no terminal, so it can never take a terminal's
        // foreground group from whoever holds it.
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    cmd
}

/// The account's login shell as this process's environment names it, when it does.
#[must_use]
pub fn account_shell() -> Option<String> {
    std::env::var("SHELL")
        .ok()
        .filter(|shell| !shell.trim().is_empty())
}

/// The home folder as this process's environment names it, when it does.
#[must_use]
pub fn account_home() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(std::path::PathBuf::from)
}

/// The folders this process's environment searches for a program, when it names any.
#[must_use]
pub fn search_path() -> Option<std::ffi::OsString> {
    std::env::var_os("PATH").filter(|path| !path.is_empty())
}

/// What `cmd` printed between the markers, or `None` without both.
#[cfg(unix)]
fn between_markers(cmd: &mut Command) -> Option<Vec<u8>> {
    between_markers_with(cmd, None)
}

/// Why a command's output was not read.
#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unanswered {
    /// It could not be started.
    NotStarted,
    /// It did not answer within [`CAPTURE_TIMEOUT`] and was ended.
    TimedOut,
    /// It answered without both markers.
    Unreadable,
}

/// As [`between_markers_with`], saying why nothing was read.
#[cfg(unix)]
fn markers_outcome(
    cmd: &mut Command,
    fork_lock: Option<&std::sync::Mutex<()>>,
) -> Result<Vec<u8>, Unanswered> {
    let out = capture_outcome(cmd, Some(ENV_END), fork_lock)?;
    let find = |hay: &[u8], needle: &[u8]| hay.windows(needle.len()).position(|w| w == needle);
    let start = find(&out, ENV_BEGIN).ok_or(Unanswered::Unreadable)? + ENV_BEGIN.len();
    let len = find(&out[start..], ENV_END).ok_or(Unanswered::Unreadable)?;
    Ok(out[start..start + len].to_vec())
}

/// As [`between_markers`], holding `fork_lock` across the start when given.
#[cfg(unix)]
fn between_markers_with(
    cmd: &mut Command,
    fork_lock: Option<&std::sync::Mutex<()>>,
) -> Option<Vec<u8>> {
    markers_outcome(cmd, fork_lock).ok()
}

/// The environment `cmd` prints between the markers.
#[cfg(unix)]
pub fn read_terminal_env(cmd: &mut Command) -> Option<HashMap<String, String>> {
    parse_env0(&between_markers(cmd)?)
}

/// A command printing the environment's entries for `names`, so the rest of what a person's shell
/// holds mostly stays in it. Not all of it: `grep` matches `^` after any newline, so a variable
/// whose value holds a newline then `NAME=` is printed whole, and only [`terminal_vars`]'s name
/// check keeps it out. `None` when a name is not a plain variable name: the shell would read it as
/// code.
fn print_only(names: &[&str]) -> Option<String> {
    let plain = |name: &&str| {
        let mut bytes = name.bytes();
        bytes
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
            && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
    };
    if names.is_empty() || !names.iter().all(plain) {
        return None;
    }
    Some(format!(
        "/usr/bin/env -0 | /usr/bin/grep -z -E '^({})='",
        names.join("|")
    ))
}

/// The values `names` have in `shell` started as a terminal starts it, and nothing else from its
/// environment. A name it does not set is absent from the map. `None` when the shell printed
/// nothing readable, or a name is not a plain variable name.
#[cfg(unix)]
pub fn terminal_vars(shell: &str, names: &[&str]) -> Option<HashMap<String, String>> {
    let body = print_only(names)?;
    let printed = env0_pairs(&between_markers(&mut terminal_shell(shell, &body))?);
    Some(
        printed
            .into_iter()
            .filter(|(name, _)| names.contains(&name.as_str()))
            .collect(),
    )
}

/// A daemon handover clears even HOME. Supply only the account and terminal identity,
/// never this process's environment or any values being requested.
#[cfg(unix)]
fn login_command(account: &crate::Account, term: &str, names: &[&str]) -> Option<Command> {
    let mut cmd = terminal_shell(account.shell.as_str(), &print_only(names)?);
    cmd.env_clear()
        .env("HOME", &account.home)
        .env("USER", &account.user)
        .env("LOGNAME", &account.user)
        .env("SHELL", &account.shell)
        .env("TERM", term);
    Some(cmd)
}

/// Read the declared variables together in one login shell. The fork lock covers only
/// spawn; one [`CAPTURE_TIMEOUT`] bounds the answer for the whole group.
#[cfg(unix)]
#[must_use]
pub fn account_variables<const N: usize>(
    account: &crate::Account,
    term: &str,
    names: [&EnvVarName; N],
    fork_lock: &std::sync::Mutex<()>,
) -> Option<[Option<String>; N]> {
    let names = names.map(EnvVarName::as_str);
    let mut cmd = login_command(account, term, &names)?;
    let printed = env0_pairs(&between_markers_with(&mut cmd, Some(fork_lock))?);
    Some(names.map(|name| printed.get(name).and_then(|value| present(value))))
}

/// The `PATH` a new terminal holds, read from `shell` started as a terminal starts it, with
/// `env` as its whole environment. Nothing this process holds reaches the shell, so the
/// answer is the startup files' own. `fork_lock` is held only while the shell starts, so a
/// process that forks under the same lock waits for that and not for the shell's answer.
/// `None` when the shell printed nothing readable, no `PATH`, an empty one or one that is not
/// UTF-8. It first waits for `fork_lock` with no bound, then may block on the shell for up to
/// [`CAPTURE_TIMEOUT`].
#[cfg(unix)]
#[must_use]
pub fn login_search_path(
    shell: &str,
    env: &[(String, String)],
    fork_lock: &std::sync::Mutex<()>,
) -> Option<std::ffi::OsString> {
    let mut cmd = terminal_shell(shell, &print_only(&["PATH"])?);
    cmd.env_clear().envs(env.iter().cloned());
    let mut printed = env0_pairs(&between_markers_with(&mut cmd, Some(fork_lock))?);
    printed
        .remove("PATH")
        .filter(|path| !path.is_empty())
        .map(std::ffi::OsString::from)
}

/// Ends `child` and reaps it. Both calls may fail only because it already ended, which is the
/// state wanted.
#[cfg(unix)]
fn end(child: &mut std::process::Child) {
    // WHY: an error here means the child already exited; there is nothing left to stop.
    let _ = child.kill();
    // WHY: the same; waiting only reaps, so a failure leaves nothing behind.
    let _ = child.wait();
}

/// What `cmd` prints up to its end, or up to and including `until` when given, or `None` when it
/// cannot start or outlives the timeout. `until` ends the read without waiting for the pipe to
/// close, because a background job an interactive shell's startup files launch keeps it open for
/// its whole life.
#[cfg(unix)]
pub fn capture_stdout(cmd: &mut Command, until: Option<&'static [u8]>) -> Option<Vec<u8>> {
    capture_with(cmd, until, None)
}

/// As [`capture_stdout`], holding `fork_lock` across the start alone when given. A poisoned
/// lock is still the lock.
#[cfg(unix)]
fn capture_with(
    cmd: &mut Command,
    until: Option<&'static [u8]>,
    fork_lock: Option<&std::sync::Mutex<()>>,
) -> Option<Vec<u8>> {
    capture_outcome(cmd, until, fork_lock).ok()
}

/// As [`capture_with`], saying why nothing was read.
#[cfg(unix)]
fn capture_outcome(
    cmd: &mut Command,
    until: Option<&'static [u8]>,
    fork_lock: Option<&std::sync::Mutex<()>>,
) -> Result<Vec<u8>, Unanswered> {
    use std::process::Stdio;
    use std::sync::PoisonError;
    use std::time::{Duration, Instant};

    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let spawned = {
        let _held = fork_lock.map(|lock| lock.lock().unwrap_or_else(PoisonError::into_inner));
        cmd.spawn()
    };
    let mut child = spawned.map_err(|_| Unanswered::NotStarted)?;
    let deadline = Instant::now() + CAPTURE_TIMEOUT;
    let result = child
        .stdout
        .take()
        .ok_or(Unanswered::NotStarted)
        .and_then(|stdout| read_until(stdout, until, deadline));
    if result.is_ok() && until.is_none() {
        // EOF need not mean the child exited: it may have closed its output early.
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            match child.try_wait() {
                Ok(Some(_)) => return result,
                Ok(None) => std::thread::sleep(left.min(Duration::from_millis(10))),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => {
                    end(&mut child);
                    return Err(Unanswered::Unreadable);
                }
            }
        }
        end(&mut child);
        return Err(Unanswered::TimedOut);
    }
    // End only our shell. Its startup jobs may survive (release child 1aa2b4ed-1805-4e11-886c-65c48f37ad1e).
    end(&mut child);
    result
}

#[cfg(unix)]
fn read_until(
    mut stdout: std::process::ChildStdout,
    until: Option<&[u8]>,
    deadline: std::time::Instant,
) -> Result<Vec<u8>, Unanswered> {
    use std::io::{Error, ErrorKind, Read};
    use std::os::fd::AsRawFd;

    let mut pipe = libc::pollfd {
        fd: stdout.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let mut buf = Vec::with_capacity(8 * 1024);
    let mut chunk = [0u8; 8 * 1024];
    while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
        let millis = i32::try_from(left.as_nanos().div_ceil(1_000_000)).unwrap_or(i32::MAX);
        // SAFETY: poll has one writable entry and stdout owns its fd for this call.
        match unsafe { libc::poll(&raw mut pipe, 1, millis) } {
            0 => continue,
            -1 if Error::last_os_error().kind() == ErrorKind::Interrupted => continue,
            -1 => return Err(Unanswered::Unreadable),
            _ => {}
        }
        // No competing reader can consume the bytes between poll and this read.
        match stdout.read(&mut chunk) {
            Ok(0) => return Ok(buf),
            Ok(n) => {
                let old_len = buf.len();
                buf.extend_from_slice(&chunk[..n]);
                if until.is_some_and(|marker| {
                    marker.is_empty() || {
                        let start = old_len.saturating_sub(marker.len() - 1);
                        buf[start..].windows(marker.len()).any(|w| w == marker)
                    }
                }) {
                    return Ok(buf);
                }
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(_) => return Err(Unanswered::Unreadable),
        }
    }
    Err(Unanswered::TimedOut)
}

/// `env -0` output as a map; `None` when it holds no variable.
#[must_use]
pub fn parse_env0(bytes: &[u8]) -> Option<HashMap<String, String>> {
    let env = env0_pairs(bytes);
    if env.is_empty() {
        return None;
    }
    Some(env)
}

/// `NAME=value` records separated by NULs, as `env -0` prints them, as a map. Empty when there
/// are none: a filtered print may rightly hold no variable.
#[must_use]
pub fn env0_pairs(bytes: &[u8]) -> HashMap<String, String> {
    bytes
        .split(|&b| b == 0)
        .filter(|chunk| !chunk.is_empty())
        .filter_map(|chunk| {
            let s = std::str::from_utf8(chunk).ok()?;
            let (k, v) = s.split_once('=')?;
            if k.is_empty() {
                return None;
            }
            Some((k.to_string(), v.to_string()))
        })
        .collect()
}

/// A value that counts: blank is the same as unset, as it is for this process's own environment.
fn present(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

/// What a new terminal said of one variable.
#[derive(Clone, PartialEq, Eq)]
pub enum TerminalAnswer {
    /// The terminal was read and holds the variable, not blank.
    Value(String),
    /// The terminal was read and lacks the variable or holds it blank. `looked_in` names both
    /// places looked.
    Absent {
        /// Where it looked, as a refusal names it.
        looked_in: &'static str,
    },
    /// The terminal was not read: `looked_in` says why. Asking again may read it.
    Unread {
        /// Where it looked and why the terminal could not be read.
        looked_in: &'static str,
    },
}

impl std::fmt::Debug for TerminalAnswer {
    /// Never the value.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Value(_) => f.write_str("Value(..)"),
            Self::Absent { looked_in } => f
                .debug_struct("Absent")
                .field("looked_in", looked_in)
                .finish(),
            Self::Unread { looked_in } => f
                .debug_struct("Unread")
                .field("looked_in", looked_in)
                .finish(),
        }
    }
}

/// Declared variables read from this process's environment, else a new terminal's.
#[derive(Debug, Clone, Default)]
pub struct EnvThenLoginShell {
    /// The shell standing in for a new terminal; `None` is [`account_shell`], found at lookup
    /// time.
    shell: Option<String>,
}

impl EnvThenLoginShell {
    /// Reads a missing variable from the account's login shell, as `SHELL` names it.
    #[must_use]
    pub const fn login_shell() -> Self {
        Self { shell: None }
    }

    /// Reads a missing variable from `shell`, started as a terminal starts it.
    #[must_use]
    pub fn shell(shell: impl Into<String>) -> Self {
        Self {
            shell: Some(shell.into()),
        }
    }

    /// Where a refusal says it looked when no terminal can be asked here, found without starting
    /// anything: no shell was given and `SHELL` names none. `None` when one can be asked.
    #[must_use]
    pub fn no_terminal(&self) -> Option<&'static str> {
        #[cfg(unix)]
        {
            (self.shell.is_none() && account_shell().is_none()).then_some(LOOKED_IN_NO_SHELL)
        }
        #[cfg(not(unix))]
        {
            // WHY: no terminal environment can be read off unix, so the shell goes unused.
            let _ = &self.shell;
            Some(LOOKED_IN_BOTH)
        }
    }

    /// What a new terminal holds for `name`, whatever this process holds. It starts a shell
    /// each time and may block on it for up to [`CAPTURE_TIMEOUT`].
    #[must_use]
    pub fn ask_terminal(
        &self,
        name: &EnvVarName,
        fork_lock: &std::sync::Mutex<()>,
    ) -> TerminalAnswer {
        #[cfg(unix)]
        {
            let Some(shell) = self.shell.clone().or_else(account_shell) else {
                return TerminalAnswer::Unread {
                    looked_in: LOOKED_IN_NO_SHELL,
                };
            };
            let Some(body) = print_only(&[name.as_str()]) else {
                return TerminalAnswer::Unread {
                    looked_in: LOOKED_IN_UNREAD_SHELL,
                };
            };
            let unread = |looked_in| TerminalAnswer::Unread { looked_in };
            match markers_outcome(&mut terminal_shell(&shell, &body), Some(fork_lock)) {
                Err(Unanswered::NotStarted) => unread(LOOKED_IN_SHELL_NOT_STARTED),
                Err(Unanswered::TimedOut) => unread(LOOKED_IN_SHELL_TIMED_OUT),
                Err(Unanswered::Unreadable) => unread(LOOKED_IN_UNREAD_SHELL),
                Ok(printed) => match env0_pairs(&printed)
                    .remove(name.as_str())
                    .and_then(|value| present(&value))
                {
                    Some(value) => TerminalAnswer::Value(value),
                    None => TerminalAnswer::Absent {
                        looked_in: LOOKED_IN_BOTH,
                    },
                },
            }
        }
        #[cfg(not(unix))]
        {
            // WHY: no terminal environment can be read off unix, so the shell goes unused.
            let _ = (&self.shell, name);
            TerminalAnswer::Absent {
                looked_in: LOOKED_IN_BOTH,
            }
        }
    }

    /// The value of each of `names`, in order: this process's own when it has one, so a variable
    /// it was given always wins; else the one a new terminal holds. Only the missing names are
    /// asked of the shell, and no shell starts when none is missing. It may block on the shell.
    ///
    /// # Errors
    /// [`ConfigError::DeclaredVarAbsent`] naming the first variable with no value in either place,
    /// and saying where it looked. Never a value.
    pub fn values<const N: usize>(
        &self,
        names: [&EnvVarName; N],
    ) -> Result<[String; N], ConfigError> {
        let mut values: [Option<String>; N] =
            names.map(|name| resolve_secret_from_env(name).ok().and_then(|v| present(&v)));

        #[cfg(unix)]
        let looked_in = {
            let missing: Vec<&str> = names
                .iter()
                .zip(&values)
                .filter(|(_, value)| value.is_none())
                .map(|(name, _)| name.as_str())
                .collect();
            if missing.is_empty() {
                LOOKED_IN_BOTH
            } else {
                match self.shell.clone().or_else(account_shell) {
                    None => LOOKED_IN_NO_SHELL,
                    Some(shell) => match terminal_vars(&shell, &missing) {
                        None => LOOKED_IN_UNREAD_SHELL,
                        Some(found) => {
                            for (name, value) in names.iter().zip(values.iter_mut()) {
                                if value.is_none() {
                                    *value = found.get(name.as_str()).and_then(|v| present(v));
                                }
                            }
                            LOOKED_IN_BOTH
                        }
                    },
                }
            }
        };
        #[cfg(not(unix))]
        let looked_in = {
            // WHY: no terminal environment can be read off unix, so the shell goes unused.
            let _ = &self.shell;
            LOOKED_IN_BOTH
        };

        if let Some(i) = values.iter().position(Option::is_none) {
            return Err(ConfigError::DeclaredVarAbsent {
                var: names[i].as_str().to_owned(),
                looked_in,
            });
        }
        Ok(values.map(Option::unwrap_or_default))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;

    mod daemon {
        use super::*;

        #[test]
        fn login_command_has_only_the_five_account_variables() {
            let account = crate::Account {
                home: "/home/example".into(),
                user: "example".into(),
                shell: "/bin/sh".into(),
            };
            let cmd = login_command(&account, "xterm-256color", &["FIRST", "SECOND", "THIRD"])
                .expect("command");
            let mut names = cmd
                .get_envs()
                .map(|(key, _)| key.to_str().expect("ascii"))
                .collect::<Vec<_>>();
            names.sort_unstable();
            assert_eq!(names, ["HOME", "LOGNAME", "SHELL", "TERM", "USER"]);
        }
    }

    #[test]
    fn output_without_both_markers_is_not_an_environment() {
        let mut no_end = Command::new("/bin/sh");
        no_end.args([
            "-c",
            "/usr/bin/printf '\\000%s\\000' HYLLA-ENV-BEGIN; /usr/bin/env -0",
        ]);
        assert_eq!(read_terminal_env(&mut no_end), None);
        let mut bare = Command::new("/bin/sh");
        bare.args(["-c", "/usr/bin/env -0"]);
        assert_eq!(read_terminal_env(&mut bare), None);
    }

    /// A name is pasted into the shell's command line, so anything but a plain name is refused
    /// before a shell starts.
    #[test]
    fn only_plain_variable_names_reach_the_shell() {
        assert!(print_only(&["APNS_KEY_ID", "_X1", "lower_ok"]).is_some());
        for bad in [
            "",
            "1ABC",
            "A-B",
            "A B",
            "A;touch x",
            "A$(x)",
            "A|B",
            "A'B",
            "A=B",
        ] {
            assert_eq!(print_only(&["OK", bad]), None, "{bad:?}");
        }
        assert_eq!(print_only(&[]), None);
        assert_eq!(terminal_vars("/bin/sh", &["A;B"]), None);
    }

    /// The shell is asked for the named variables only; every other one it holds stays in it.
    #[test]
    fn only_the_named_variables_come_back_from_the_shell() {
        let mut cmd = terminal_shell(
            "/bin/sh",
            &print_only(&["HYLLA_TV_A", "HYLLA_TV_C"]).expect("plain"),
        );
        cmd.env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HYLLA_TV_A", "a value\nwith a newline and = sign")
            .env("HYLLA_TV_AB", "a longer name sharing the prefix")
            .env("HYLLA_TV_B", "not asked for")
            .env("HYLLA_TV_C", "");
        let printed = env0_pairs(&between_markers(&mut cmd).expect("both markers"));
        assert_eq!(
            printed,
            HashMap::from([
                (
                    "HYLLA_TV_A".to_owned(),
                    "a value\nwith a newline and = sign".to_owned()
                ),
                ("HYLLA_TV_C".to_owned(), String::new()),
            ])
        );
    }

    // A copy of hylla-test-support's `admit`; it folds into one shared helper when the crate map is ruled. Card tests-program-start-helper-for-the-sessions-and-config-crates-2026-11-15.
    mod warm_up {
        use std::path::Path;
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};

        /// How long macOS may take to admit a program file it has never started. This bounds the
        /// OS, never the code under test: past it the machine is at fault, and the failure says
        /// so. It is not a limit on our code and must never be used to cover a wait on it.
        pub const ADMISSION_BOUND: Duration = Duration::from_secs(120);

        /// The argument [`admit`] passes to a test's own script. A script that starts with
        /// [`SCRIPT_ADMIT_LINE`] exits 0 on it at once, before it leaves any evidence a test reads.
        pub const ADMIT_ARG: &str = "--hylla-test-admit";

        /// The first line after a test script's shebang: it ends the script at once when [`admit`]
        /// runs it with [`ADMIT_ARG`], so the warm-up writes nothing the test later asserts on.
        pub const SCRIPT_ADMIT_LINE: &str = "[ \"$1\" = --hylla-test-admit ] && exit 0\n";

        /// Starts `program` with `args` once and waits for it to exit 0, so macOS has admitted
        /// this file before a test starts it under the test's own limit. Call it after each write
        /// of the file: a new file, even at an old path, is checked again.
        ///
        /// The start runs on a thread of its own, since the OS may hold the start itself, so the
        /// whole warm-up is bounded by [`ADMISSION_BOUND`].
        pub fn admit(program: &Path, args: &[&str]) {
            let shown = std::iter::once(program.display().to_string())
                .chain(args.iter().map(|a| (*a).to_owned()))
                .collect::<Vec<_>>()
                .join(" ");
            let late = || {
                format!(
                    "macOS did not start a new program file within {}s: `{shown}`. This bounds \
                     the OS's check of a new file, not the code under test",
                    ADMISSION_BOUND.as_secs()
                )
            };
            let deadline = Instant::now() + ADMISSION_BOUND;
            let mut command = Command::new(program);
            command
                .args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped());
            let (started, spawned) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                // WHY: the receiver is gone only once the test has already failed on the bound.
                let _ = started.send(command.spawn());
            });
            // A start still held past the bound is left to its thread: the test fails here
            // either way, and the program exits at once on these arguments once the OS lets it.
            let mut child = spawned
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap_or_else(|_| panic!("{}", late()))
                .unwrap_or_else(|e| panic!("admit: cannot start `{shown}`: {e}"));
            let status = loop {
                if let Some(status) = child
                    .try_wait()
                    .unwrap_or_else(|e| panic!("cannot poll `{shown}`: {e}"))
                {
                    break status;
                }
                if Instant::now() > deadline {
                    let _ = child.kill(); // WHY: the panic below is the verdict.
                    let _ = child.wait();
                    panic!("{}", late());
                }
                std::thread::sleep(Duration::from_millis(20));
            };
            let stderr = child
                .wait_with_output()
                .map(|out| String::from_utf8_lossy(&out.stderr).into_owned())
                .unwrap_or_default();
            assert!(status.success(), "`{shown}` exited {status}: {stderr}");
        }

        /// The script line and the argument are two spellings of one word: a mismatch would run
        /// the whole script on every warm-up.
        #[test]
        fn the_script_line_ends_on_the_admit_argument() {
            assert_eq!(
                SCRIPT_ADMIT_LINE,
                format!("[ \"$1\" = {ADMIT_ARG} ] && exit 0\n")
            );
        }
    }

    use warm_up::{ADMIT_ARG, SCRIPT_ADMIT_LINE, admit};

    /// A stand-in for a login shell whose environment is exactly `env`, so nothing the test
    /// process inherited reaches it. It skips the terminal flags and runs the command it is given.
    /// macOS has already started it once, so [`CAPTURE_TIMEOUT`] times the shell read, not the
    /// OS's check of a new file. That start writes nothing.
    fn fake_shell(dir: &Path, env: &[&str]) -> String {
        use std::os::unix::fs::PermissionsExt as _;
        let quoted: Vec<String> = env.iter().map(|pair| format!("'{pair}'")).collect();
        let script = format!(
            "#!/bin/sh\n{SCRIPT_ADMIT_LINE}while [ \"$#\" -gt 0 ] && [ \"$1\" != -c ]; do shift; \
             done\nexec /usr/bin/env -i PATH=/usr/bin:/bin {} /bin/sh \"$@\"\n",
            quoted.join(" ")
        );
        let path = dir.join("fake-shell");
        std::fs::write(&path, script).expect("write the shell");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        admit(&path, &[ADMIT_ARG]);
        path.to_str().expect("utf-8").to_owned()
    }

    /// Another variable whose value holds a newline then an asked name and `=` never comes back as
    /// that name, nor as itself: `grep` lets its whole entry through, and the name check drops it.
    #[test]
    fn a_value_holding_an_asked_name_after_a_newline_never_comes_back() {
        let dir = tempfile::tempdir().expect("tempdir");
        let decoy = "HYLLA_TV_OTHER=x\nAPNS_KEY_ID=from-another-value";
        for (set, want) in [
            (
                vec![decoy, "APNS_KEY_ID=from-the-shell"],
                HashMap::from([("APNS_KEY_ID".to_owned(), "from-the-shell".to_owned())]),
            ),
            (vec![decoy], HashMap::new()),
        ] {
            let shell = fake_shell(dir.path(), &set);

            // Where grep lets the decoy through, the name check is what drops it.
            #[cfg(target_os = "macos")]
            {
                let raw = env0_pairs(
                    &between_markers(&mut terminal_shell(
                        &shell,
                        &print_only(&["APNS_KEY_ID"]).expect("plain"),
                    ))
                    .expect("both markers"),
                );
                assert!(
                    raw.contains_key("HYLLA_TV_OTHER"),
                    "grep printed the decoy, so this test reaches the name check"
                );
            }

            assert_eq!(terminal_vars(&shell, &["APNS_KEY_ID"]), Some(want));
        }
    }

    /// A stand-in login shell that ignores the command it is given and runs `body` instead.
    /// macOS has already started it once, so [`CAPTURE_TIMEOUT`] times the shell read, not the
    /// OS's check of a new file. That start writes nothing.
    fn path_shell(dir: &Path, body: &str) -> String {
        use std::os::unix::fs::PermissionsExt as _;
        let path = dir.join("path-shell");
        std::fs::write(&path, format!("#!/bin/sh\n{SCRIPT_ADMIT_LINE}{body}\n"))
            .expect("write the shell");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        admit(&path, &[ADMIT_ARG]);
        path.to_str().expect("utf-8").to_owned()
    }

    /// The shell line that prints `PATH=<value>` between the markers.
    fn print_path(value: &str) -> String {
        format!(
            "/usr/bin/printf '\\000%s\\000' HYLLA-ENV-BEGIN; \
             /usr/bin/printf 'PATH=%s\\000' {value}; \
             /usr/bin/printf '\\000%s\\000' HYLLA-ENV-END"
        )
    }

    /// It fails when the `PATH` a login shell prints between the markers is not what comes back.
    #[test]
    fn the_login_shells_path_comes_back() {
        let dir = tempfile::tempdir().expect("tempdir");
        let shell = path_shell(dir.path(), &print_path("/x"));
        let lock = std::sync::Mutex::new(());

        let got = login_search_path(&shell, &[], &lock);

        assert_eq!(got, Some(std::ffi::OsString::from("/x")));
    }

    /// It fails when the shell is not asked for `PATH`, or its answer is not read back.
    #[test]
    fn the_path_a_login_shell_exports_comes_back() {
        let dir = tempfile::tempdir().expect("tempdir");
        let shell = fake_shell(dir.path(), &["PATH=/from-startup", "OTHER=x"]);
        let lock = std::sync::Mutex::new(());

        let got = login_search_path(&shell, &[], &lock);

        assert_eq!(got, Some(std::ffi::OsString::from("/from-startup")));
    }

    /// It fails when an empty `PATH`, or none at all, comes back as a value.
    #[test]
    fn an_empty_or_missing_path_is_none() {
        let lock = std::sync::Mutex::new(());
        for body in [
            print_path("''"),
            "/usr/bin/printf '\\000%s\\000' HYLLA-ENV-BEGIN HYLLA-ENV-END".to_owned(),
        ] {
            let dir = tempfile::tempdir().expect("tempdir");
            let shell = path_shell(dir.path(), &body);

            assert_eq!(login_search_path(&shell, &[], &lock), None, "{body}");
        }
    }

    #[test]
    fn the_terminal_key_shell_waits_for_the_hosts_fork_lock() {
        use std::sync::{Mutex, mpsc};
        use std::time::Duration;

        static LOCK: Mutex<()> = Mutex::new(());
        let dir = tempfile::tempdir().expect("tempdir");
        let started = dir.path().join("started");
        let shell = path_shell(dir.path(), &format!(": > '{}'", started.display()));
        let held = LOCK.lock().expect("hold the host lock");
        let (ready, asking) = mpsc::sync_channel(0);
        let (done, answered) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let name = EnvVarName::parse("embed", "LS_LOCK_TEST".to_owned()).unwrap();
            ready.send(()).unwrap();
            let _ = EnvThenLoginShell::shell(shell).ask_terminal(&name, &LOCK);
            done.send(()).unwrap();
        });
        asking.recv_timeout(CAPTURE_TIMEOUT).expect("worker ready");
        let waited = matches!(
            answered.recv_timeout(Duration::from_millis(300)),
            Err(mpsc::RecvTimeoutError::Timeout)
        );
        let started_while_locked = started.exists();
        drop(held);
        worker.join().expect("key reader");
        assert!(
            waited && !started_while_locked,
            "shell started while host held its fork lock"
        );
        assert!(started.exists(), "shell starts after release");
    }

    /// It fails when the fork lock is held past the shell's start, while its answer is read.
    #[test]
    fn the_fork_lock_is_free_while_the_shell_answers() {
        use std::sync::mpsc;
        use std::time::{Duration, Instant};

        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let dir = tempfile::tempdir().expect("tempdir");
        let started = dir.path().join("started");
        let release = dir.path().join("release");
        let shell = path_shell(
            dir.path(),
            &format!(
                ": > '{}'\nwhile [ ! -e '{}' ]; do /bin/sleep 0.02; done\n{}",
                started.display(),
                release.display(),
                print_path("/x")
            ),
        );

        let (sent, answer) = mpsc::channel();
        let asker = std::thread::spawn(move || {
            // WHY: the receiver is gone only once the test has already failed.
            let _ = sent.send(login_search_path(&shell, &[], &LOCK));
        });

        let deadline = Instant::now() + CAPTURE_TIMEOUT;
        while !started.exists() {
            assert!(Instant::now() < deadline, "the shell never started");
            std::thread::sleep(Duration::from_millis(5));
        }
        let lock_deadline = Instant::now() + Duration::from_millis(100);
        let taken = loop {
            if let Ok(guard) = LOCK.try_lock() {
                break Some(guard);
            }
            if Instant::now() > lock_deadline {
                break None;
            }
            std::thread::sleep(Duration::from_millis(1));
        };
        let free = taken.is_some();
        drop(taken);
        std::fs::write(&release, b"").expect("release the shell");

        let got = answer
            .recv_timeout(CAPTURE_TIMEOUT + Duration::from_secs(5))
            .expect("the shell answered");
        asker.join().expect("the asking thread");
        assert!(free, "the fork lock was held while the shell answered");
        assert_eq!(got, Some(std::ffi::OsString::from("/x")));
    }

    /// It fails when the shell inherits this process's environment, or lacks the one given.
    #[test]
    fn the_shell_sees_only_the_environment_given() {
        let dir = tempfile::tempdir().expect("tempdir");
        let shell = path_shell(
            dir.path(),
            &format!(
                "p=$(/usr/bin/printenv PATH)\nh=$(/usr/bin/printenv HOME)\n{}",
                print_path("\"${p:-none}:${h:-none}\"")
            ),
        );
        let _env = crate::lock_env();
        let _path = crate::RestoreVar::set("PATH", "/should-not-leak");
        let lock = std::sync::Mutex::new(());
        let home = dir.path().display().to_string();
        let env = [("HOME".to_owned(), home.clone())];

        let got = login_search_path(&shell, &env, &lock);

        assert_eq!(got, Some(std::ffi::OsString::from(format!("none:{home}"))));
    }

    /// Three variable names no other test declares, each unset for the test's life. The caller
    /// holds `lock_env` for as long as the returned guards live.
    struct Names {
        names: [&'static str; 3],
        _unset: [crate::RestoreVar; 3],
    }

    impl Names {
        fn new(names: [&'static str; 3]) -> Self {
            Self {
                names,
                _unset: names.map(crate::RestoreVar::unset),
            }
        }

        fn parsed(&self) -> [EnvVarName; 3] {
            self.names
                .map(|n| EnvVarName::parse("notify", n.to_owned()).expect("a name"))
        }
    }

    /// A stand-in for the person's login shell, written into `dir`. It records the arguments it
    /// was started with, one per line, in `shell-ran`; exports `exports` as their startup files
    /// would; then runs the command it was given with `/bin/sh`. macOS has already started it
    /// once, recording nothing, so [`CAPTURE_TIMEOUT`] times the shell read, not the OS's check of
    /// a new file.
    fn fake_login_shell(dir: &Path, exports: &[(&str, &str)]) -> (String, PathBuf) {
        use std::os::unix::fs::PermissionsExt as _;
        let ran = dir.join("shell-ran");
        let mut script = format!(
            "#!/bin/sh\n{SCRIPT_ADMIT_LINE}printf '%s\\n' \"$@\" > '{}'\n",
            ran.display()
        );
        for (name, value) in exports {
            script.push_str(&format!("export {name}='{value}'\n"));
        }
        script.push_str("while [ \"$#\" -gt 0 ] && [ \"$1\" != -c ]; do shift; done\n");
        script.push_str("exec /bin/sh \"$@\"\n");
        let path = dir.join("fake-login-shell");
        std::fs::write(&path, script).expect("write the shell");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        admit(&path, &[ADMIT_ARG]);
        assert!(
            !ran.exists(),
            "the warm-up start was recorded as a shell run"
        );
        (path.to_str().expect("utf-8").to_owned(), ran)
    }

    #[test]
    fn account_variables_read_three_declared_names_or_report_no_answer() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (shell, _) = fake_login_shell(
            dir.path(),
            &[
                ("WATCH_THIRD", "three"),
                ("WATCH_FIRST", "one"),
                ("WATCH_SECOND", " two "),
            ],
        );
        let mut account = crate::Account {
            home: dir.path().to_str().expect("utf-8").into(),
            user: "example".into(),
            shell: shell.into(),
        };
        let names = ["WATCH_FIRST", "WATCH_SECOND", "WATCH_THIRD"]
            .map(|name| EnvVarName::parse("notify", name.into()).expect("variable name"));
        let fork = std::sync::Mutex::new(());
        let read = |account: &crate::Account| {
            account_variables(account, "xterm-256color", names.each_ref(), &fork)
        };
        assert_eq!(
            read(&account),
            Some([Some("one".into()), Some("two".into()), Some("three".into())])
        );
        account.shell = path_shell(dir.path(), "exit 1").into();
        assert_eq!(read(&account), None);
    }

    fn values(source: &EnvThenLoginShell, names: &Names) -> Result<[String; 3], ConfigError> {
        let [a, b, c] = names.parsed();
        source.values([&a, &b, &c])
    }

    /// A variable in this process's own environment wins, and no shell starts.
    #[test]
    fn this_processs_environment_is_read_first_and_no_shell_starts() {
        let dir = tempfile::tempdir().expect("tempdir");
        let _env = crate::lock_env();
        let names = Names::new(["LS_OWN_TEAM", "LS_OWN_KID", "LS_OWN_KEY"]);
        let (shell, ran) = fake_login_shell(
            dir.path(),
            &[
                (names.names[0], "shell-team"),
                (names.names[1], "shell-kid"),
                (names.names[2], "shell-key"),
            ],
        );
        let _own = [
            crate::RestoreVar::set(names.names[0], "own-team"),
            crate::RestoreVar::set(names.names[1], " own-kid "),
            crate::RestoreVar::set(names.names[2], "own-key"),
        ];

        let got = values(&EnvThenLoginShell::shell(shell), &names).expect("all three");

        assert_eq!(got, ["own-team", "own-kid", "own-key"]);
        assert!(!ran.exists(), "no shell started");
    }

    /// A variable this process lacks is read from a new terminal, which is asked for the missing
    /// names alone; one this process holds still wins over the terminal's.
    #[test]
    fn a_variable_this_process_lacks_is_read_from_a_new_terminal_asking_for_it_alone() {
        let dir = tempfile::tempdir().expect("tempdir");
        let _env = crate::lock_env();
        let names = Names::new(["LS_SHELL_TEAM", "LS_SHELL_KID", "LS_SHELL_KEY"]);
        let (shell, ran) = fake_login_shell(
            dir.path(),
            &[
                (names.names[0], "shell-team"),
                (names.names[1], "shell-kid"),
                (names.names[2], "shell-key"),
            ],
        );
        let _own = crate::RestoreVar::set(names.names[0], "own-team");

        let got = values(&EnvThenLoginShell::shell(shell), &names).expect("all three");

        assert_eq!(got, ["own-team", "shell-kid", "shell-key"]);
        let args = std::fs::read_to_string(&ran).expect("the shell ran");
        let mut lines = args.lines();
        assert_eq!(
            (lines.next(), lines.next(), lines.next()),
            (Some("-i"), Some("-l"), Some("-c"))
        );
        assert!(
            args.contains(&format!(
                "grep -z -E '^({}|{})='",
                names.names[1], names.names[2]
            )),
            "the shell is asked for the two missing names alone: {args}"
        );
        assert!(!args.contains(names.names[0]), "{args}");
    }

    /// With no shell given, the one `SHELL` names is the terminal asked: a server started by an
    /// agent harness finds the person's exports the same way the desktop app does.
    #[test]
    fn with_no_shell_given_the_one_shell_names_is_asked() {
        let dir = tempfile::tempdir().expect("tempdir");
        let _env = crate::lock_env();
        let names = Names::new(["LS_ACCOUNT_TEAM", "LS_ACCOUNT_KID", "LS_ACCOUNT_KEY"]);
        let (shell, ran) = fake_login_shell(
            dir.path(),
            &[
                (names.names[0], "shell-team"),
                (names.names[1], "shell-kid"),
                (names.names[2], "shell-key"),
            ],
        );
        let _shell = crate::RestoreVar::set("SHELL", &shell);
        let got = values(&EnvThenLoginShell::login_shell(), &names);

        assert_eq!(
            got.expect("all three"),
            ["shell-team", "shell-kid", "shell-key"]
        );
        assert!(ran.exists(), "the shell SHELL names was started");
    }

    /// A variable in neither place is a loud failure naming it, never a guess, and the error
    /// carries no value either place held.
    #[test]
    fn a_variable_in_neither_place_fails_naming_it_and_no_value() {
        let dir = tempfile::tempdir().expect("tempdir");
        let _env = crate::lock_env();
        let names = Names::new(["LS_NOWHERE_TEAM", "LS_NOWHERE_KID", "LS_NOWHERE_KEY"]);
        let (shell, _) = fake_login_shell(
            dir.path(),
            &[
                (names.names[0], "shell-team"),
                (names.names[2], "shell-key"),
            ],
        );
        let _own = crate::RestoreVar::set(names.names[2], "own-key");

        let err = values(&EnvThenLoginShell::shell(shell), &names).expect_err("no key id anywhere");

        assert!(
            matches!(&err, ConfigError::DeclaredVarAbsent { var, looked_in }
                if *var == names.names[1] && *looked_in == LOOKED_IN_BOTH),
            "{err}"
        );
        let text = err.to_string();
        assert!(
            text.contains(names.names[1]) && text.contains("a new terminal's"),
            "{text}"
        );
        for value in ["shell-team", "shell-key", "own-key"] {
            assert!(!text.contains(value), "{text}");
            assert!(!format!("{err:?}").contains(value), "{err:?}");
        }
    }

    /// A shell that prints nothing readable fails naming the first missing variable, and says the
    /// terminal could not be read rather than that the variable is unset there.
    #[test]
    fn a_terminal_that_cannot_be_read_fails_saying_so() {
        let dir = tempfile::tempdir().expect("tempdir");
        let _env = crate::lock_env();
        let names = Names::new(["LS_UNREAD_TEAM", "LS_UNREAD_KID", "LS_UNREAD_KEY"]);
        let broken = dir.path().join("broken-shell");
        std::fs::write(&broken, "#!/bin/sh\nexit 1\n").expect("write");
        std::fs::set_permissions(&broken, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .expect("chmod");
        let _own = crate::RestoreVar::set(names.names[0], "own-team");

        let err = values(
            &EnvThenLoginShell::shell(broken.to_str().expect("utf-8")),
            &names,
        )
        .expect_err("unreadable");

        assert!(
            matches!(&err, ConfigError::DeclaredVarAbsent { var, looked_in }
                if *var == names.names[1] && *looked_in == LOOKED_IN_UNREAD_SHELL),
            "{err}"
        );
        assert!(err.to_string().contains("could not be read"), "{err}");
    }

    /// A terminal asked for one variable says whether it holds it, and when it could not be read,
    /// says why, so a caller can ask again. No value reaches the answer's `Debug`.
    #[test]
    fn a_terminal_asked_for_one_variable_says_what_it_holds_or_why_it_was_not_read() {
        const NAME: &str = "LS_ASK_ONE_KEY";
        let name = EnvVarName::parse("embed", NAME.to_owned()).expect("a name");
        let dir = tempfile::tempdir().expect("tempdir");
        let exporting = |sub: &str, exports: &[(&str, &str)]| {
            let at = dir.path().join(sub);
            std::fs::create_dir(&at).expect("a folder");
            fake_login_shell(&at, exports).0
        };
        let silent = path_shell(dir.path(), "exit 0");
        let cases = [
            (
                "the terminal exports it",
                exporting("value", &[(NAME, " sk-fake-terminal ")]),
                TerminalAnswer::Value("sk-fake-terminal".to_owned()),
            ),
            (
                "the terminal holds it blank",
                exporting("blank", &[(NAME, "  ")]),
                TerminalAnswer::Absent {
                    looked_in: LOOKED_IN_BOTH,
                },
            ),
            (
                "the terminal lacks it",
                exporting("lacks", &[("LS_ASK_OTHER", "x")]),
                TerminalAnswer::Absent {
                    looked_in: LOOKED_IN_BOTH,
                },
            ),
            (
                "the shell printed nothing readable",
                silent,
                TerminalAnswer::Unread {
                    looked_in: LOOKED_IN_UNREAD_SHELL,
                },
            ),
            (
                "the shell could not start",
                dir.path().join("no-such-shell").display().to_string(),
                TerminalAnswer::Unread {
                    looked_in: LOOKED_IN_SHELL_NOT_STARTED,
                },
            ),
        ];
        for (case, shell, want) in cases {
            let got =
                EnvThenLoginShell::shell(shell).ask_terminal(&name, &std::sync::Mutex::new(()));
            assert_eq!(got, want, "{case}");
            assert!(!format!("{got:?}").contains("sk-fake"), "{case}: {got:?}");
        }
    }

    /// A terminal that cannot be asked is known without starting anything: none was given and
    /// `SHELL` names none.
    #[test]
    fn no_terminal_is_known_when_no_shell_is_named() {
        let _env = crate::lock_env();
        let _shell = crate::RestoreVar::unset("SHELL");
        assert_eq!(
            EnvThenLoginShell::login_shell().no_terminal(),
            Some(LOOKED_IN_NO_SHELL)
        );
        assert_eq!(EnvThenLoginShell::shell("/bin/sh").no_terminal(), None);
        let _named = crate::RestoreVar::set("SHELL", "/bin/sh");
        assert_eq!(EnvThenLoginShell::login_shell().no_terminal(), None);
    }

    #[test]
    fn terminal_timeout_releases_stdout_held_by_a_background_job() {
        use std::time::Duration;

        let dir = tempfile::tempdir().expect("tempdir");
        let witness = dir.path().join("job");
        let shell = path_shell(
            dir.path(),
            r#"/usr/bin/perl -e 'alarm 30; open my $f, ">", "job" or die; flock $f, 2 or die;
                $SIG{PIPE} = "IGNORE"; until (-e "returned") { select undef, undef, undef, 0.02 }
                my $n = syswrite STDOUT, "x";
                syswrite $f, (!defined($n) && $!{EPIPE} ? "broken pipe" : "reader still open")' &
                wait"#,
        );
        let mut cmd = terminal_shell(&shell, ":");
        cmd.env_clear().current_dir(dir.path());
        let (send, done) = std::sync::mpsc::channel();
        let capture = std::thread::spawn(move || send.send(capture_outcome(&mut cmd, None, None)));
        let outcome = done.recv_timeout(CAPTURE_TIMEOUT + Duration::from_secs(5));
        std::fs::write(dir.path().join("returned"), b"").expect("release the writer");
        let outcome = outcome.expect("capture returned before the writer exited");
        capture.join().expect("capture thread").expect("sent");
        let file = std::fs::File::open(&witness).expect("job started");
        file.lock_shared().expect("bounded writer finished");
        assert_eq!(outcome, Err(Unanswered::TimedOut));
        assert_eq!(std::fs::read_to_string(witness).unwrap(), "broken pipe");
    }

    /// A shell that did not answer in time is named with the bound it outlived.
    #[test]
    fn a_terminal_that_did_not_answer_names_the_bound() {
        let bound = format!("within {} seconds", CAPTURE_TIMEOUT.as_secs());
        assert!(LOOKED_IN_SHELL_TIMED_OUT.ends_with(&bound), "{bound}");
    }

    /// The shell child leads a session of its own, so it can never take the terminal's
    /// foreground group: its process group is its own, not this test's.
    #[test]
    fn the_shell_child_leads_its_own_session() {
        let dir = tempfile::tempdir().expect("tempdir");
        let ids = dir.path().join("ids");
        let shell = path_shell(
            dir.path(),
            &format!(
                "echo \"$$ $(/bin/ps -o pgid= -p $$)\" > '{}'",
                ids.display()
            ),
        );
        let name = EnvVarName::parse("embed", "LS_SESSION_KEY".to_owned()).expect("a name");

        let _ = EnvThenLoginShell::shell(shell).ask_terminal(&name, &std::sync::Mutex::new(()));

        let recorded = std::fs::read_to_string(&ids).expect("the shell ran");
        let mut parts = recorded.split_whitespace();
        let (pid, group) = (parts.next(), parts.next());
        assert!(pid.is_some() && pid == group, "pid and group: {recorded}");
        // SAFETY: `getpgrp` reads this process's own group and cannot fail.
        let ours = unsafe { libc::getpgrp() }.to_string();
        assert_ne!(group, Some(ours.as_str()), "{recorded}");
    }

    /// With no shell given and `SHELL` unset, nothing is guessed: the failure says no login shell
    /// is known.
    #[test]
    fn with_no_shell_known_the_failure_says_so() {
        let _env = crate::lock_env();
        let names = Names::new(["LS_NOSHELL_TEAM", "LS_NOSHELL_KID", "LS_NOSHELL_KEY"]);
        let _shell = crate::RestoreVar::unset("SHELL");
        let err =
            values(&EnvThenLoginShell::login_shell(), &names).expect_err("nothing set, no shell");
        assert!(
            matches!(&err, ConfigError::DeclaredVarAbsent { var, looked_in }
                if *var == names.names[0] && *looked_in == LOOKED_IN_NO_SHELL),
            "{err}"
        );
    }
}
