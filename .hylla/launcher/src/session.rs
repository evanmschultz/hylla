//! An agent's live session: whether one runs, the pid it is recorded under, and a start that
//! hands the session to a terminal of its own instead of this process.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use camino::Utf8Path;

use crate::error::{LaunchError, io};
use crate::home::{Place, sh_quote};
use crate::launch::Launch;
use crate::record::{
    SPAWN_PID_FILE, SPAWN_SCRIPT_FILE, STATE_FILE, State, read_json, write_json, write_owner_script,
};

/// How long a spawn waits for its session to record its pid and become claude.
pub const DEFAULT_SPAWN_WAIT_SECS: u64 = 30;

/// Whether `pid` is a running process whose argv carries `--name=<name>`, which every argv the
/// launcher builds holds. A reused pid running anything else is not this agent's session.
pub fn is_live(pid: u32, name: &str) -> Result<bool, LaunchError> {
    let out = Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "args="])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| LaunchError::Ps {
            pid,
            why: e.to_string(),
        })?;
    // ps exits non-zero when no process has the id; that is the answer, not a failure.
    if !out.status.success() {
        return Ok(false);
    }
    let token = format!("--name={name}");
    Ok(String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .any(|arg| arg == token))
}

/// The recorded pid of `name`'s session while it is live.
pub fn live_pid(place: &Place, name: &str) -> Result<Option<u32>, LaunchError> {
    let (_, records) = place.agent(name)?;
    let state: State = read_json(&records.as_std_path().join(STATE_FILE))?;
    match state.pid {
        Some(pid) if is_live(pid, name)? => Ok(Some(pid)),
        _ => Ok(None),
    }
}

/// Refuses a start while `name` has a live session: the start would mint over its board name
/// and remove the run dir it serves from.
pub fn check_not_live(place: &Place, name: &str) -> Result<(), LaunchError> {
    match live_pid(place, name)? {
        Some(pid) => Err(LaunchError::LiveSession {
            name: name.to_owned(),
            pid,
        }),
        None => Ok(()),
    }
}

/// Records `pid` as `name`'s session.
pub fn record_pid(place: &Place, name: &str, pid: u32) -> Result<(), LaunchError> {
    let (_, records) = place.agent(name)?;
    let path = records.as_std_path().join(STATE_FILE);
    let mut state: State = read_json(&path)?;
    state.pid = Some(pid);
    write_json(&path, &state)
}

/// Where a spawned session runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Terminal {
    /// A new window or tab of macOS Terminal, opened in the background so it takes no focus.
    MacTerminal,
    /// A program given the script's path as its one argument, which must run it detached.
    Program(String),
}

impl Terminal {
    fn command(&self, script: &Utf8Path) -> (String, Command) {
        match self {
            Terminal::MacTerminal => {
                let mut cmd = Command::new("open");
                cmd.args(["-g", "-a", "Terminal"]).arg(script);
                ("open".to_owned(), cmd)
            }
            Terminal::Program(program) => {
                let mut cmd = Command::new(program);
                cmd.arg(script);
                (program.clone(), cmd)
            }
        }
    }
}

/// The script a spawn hands its terminal: it writes its own pid to `pid_file` through a sibling,
/// enters the home, and execs the argv with the launch's variables, so the pid it wrote is
/// claude's. Every word is quoted for the shell; nothing in it is read as shell syntax.
pub fn spawn_script(launch: &Launch, pid_file: &Utf8Path) -> String {
    let tmp = format!("{pid_file}.tmp");
    let mut exec = vec!["exec".to_owned(), "env".to_owned()];
    exec.extend(
        launch
            .env
            .iter()
            .map(|(k, v)| sh_quote(&format!("{k}={v}"))),
    );
    exec.extend(launch.argv.iter().map(|a| sh_quote(a)));
    format!(
        "#!/bin/sh\n# Written by hylla-agent spawn on every spawn; edits are lost.\nprintf '%s\\n' \
         \"$$\" > {tmp} && mv {tmp} {pid} || exit 1\ncd {home} || exit 1\n{exec}\n",
        tmp = sh_quote(&tmp),
        pid = sh_quote(pid_file.as_str()),
        home = sh_quote(launch.home.as_str()),
        exec = exec.join(" "),
    )
}

/// Starts a prepared launch of `name` in `terminal`, waits up to `wait` for the session to record
/// its pid and become claude, records that pid and returns it. Every failure is returned as it
/// happened; nothing is tried twice.
pub fn spawn(
    place: &Place,
    name: &str,
    launch: &Launch,
    terminal: &Terminal,
    wait: Duration,
) -> Result<u32, LaunchError> {
    let (_, records) = place.agent(name)?;
    let pid_file = records.join(SPAWN_PID_FILE);
    let script = records.join(SPAWN_SCRIPT_FILE);
    match std::fs::remove_file(&pid_file) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(io(&pid_file)(e)),
    }
    write_owner_script(
        script.as_std_path(),
        spawn_script(launch, &pid_file).as_bytes(),
    )?;
    let (program, mut cmd) = terminal.command(&script);
    let out = cmd
        .stdin(Stdio::null())
        .output()
        .map_err(|source| LaunchError::TerminalSpawn {
            program: program.clone(),
            source,
        })?;
    if !out.status.success() {
        return Err(LaunchError::TerminalFailed {
            program,
            code: out.status.code(),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        });
    }
    let deadline = Instant::now() + wait;
    let pid = loop {
        match std::fs::read_to_string(&pid_file) {
            Ok(text) => {
                break text
                    .trim()
                    .parse::<u32>()
                    .map_err(|_| LaunchError::BadPid {
                        path: pid_file.clone().into(),
                        text,
                    })?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(io(&pid_file)(e)),
        }
        if Instant::now() >= deadline {
            return Err(LaunchError::SpawnNoPid {
                name: name.to_owned(),
                path: pid_file.into(),
                secs: wait.as_secs(),
            });
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    // The script writes its pid just before its exec, so it may still be the shell.
    loop {
        if is_live(pid, name)? {
            record_pid(place, name, pid)?;
            return Ok(pid);
        }
        if !process_exists(pid)? {
            return Err(LaunchError::SpawnExited {
                name: name.to_owned(),
                pid,
            });
        }
        if Instant::now() >= deadline {
            return Err(LaunchError::SpawnNoSession {
                name: name.to_owned(),
                pid,
                secs: wait.as_secs(),
            });
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn process_exists(pid: u32) -> Result<bool, LaunchError> {
    let status = Command::new("ps")
        .args(["-p", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| LaunchError::Ps {
            pid,
            why: e.to_string(),
        })?;
    Ok(status.success())
}
