//! The board server every agent reaches, minted through Hylla's built-in lagom gate.
//!
//! `hylla policy mint` narrows a sealed ceiling to one session and prints the `mcpServers` entry
//! that has the hylla binary replay the persisted record (`lagom-gate refire --record ...`). The
//! launcher writes that entry as the agent's MCP config, so a session never reaches a raw
//! `hylla serve`. Each mint claims its own run dir under the data root; the launcher removes a
//! run dir only by the path it recorded, after checking it is one the mint lays out and that its
//! record serves the board under the name the run dir was minted for.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Component, Path};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use camino::{Utf8Path, Utf8PathBuf};
use serde_json::Value;

use crate::board::{Server, kill_group};
use crate::error::MintError;

/// The variable that names Hylla's data root.
pub const DATA_DIR_VAR: &str = "HYLLA_DATA_DIR";
/// Where a mint's run dirs live, below the data root.
pub const RUNS_DIR: &str = "agent-runs/runs";
/// The name a mint gives every run dir it claims.
pub const RUN_PREFIX: &str = "session-";
/// The record inside a run dir.
pub const RECORD: &str = "lagom/mint.json";
/// The board name the compaction hook posts as.
pub const LAUNCHER_CHANNEL: &str = "launcher";
/// The ceiling the compaction hook's own mint narrows: the board, and no corpus.
pub const HOOK_CEILING: &str = "board-agent";
/// The gate's argv before the record path.
const GATE_ARGS: [&str; 3] = ["lagom-gate", "refire", "--record"];
/// The gate's flag before the record's digest, which follows the record path.
const DIGEST_FLAG: &str = "--sha256";

/// The sealed ceiling each role is minted from. A role with none is never started: the launcher
/// starts no agent whose reach no ceiling declares.
pub fn ceiling_for_role(role: &str) -> Option<&'static str> {
    match role {
        "builder" => Some("builder"),
        "planner" => Some("planner"),
        "researcher" => Some("researcher"),
        _ => None,
    }
}

/// `path` as the hylla program: absolute, a file, and executable by someone.
pub fn check_program(path: &Path) -> Result<Utf8PathBuf, MintError> {
    let bad = |why: &'static str| MintError::BadProgram {
        path: path.to_owned(),
        why,
    };
    if !path.is_absolute() {
        return Err(bad("is not an absolute path"));
    }
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(bad("is absent")),
        Err(source) => {
            return Err(MintError::Io {
                path: path.to_owned(),
                source,
            });
        }
    };
    if !meta.is_file() {
        return Err(bad("is not a file"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            return Err(bad("is not executable"));
        }
    }
    Utf8PathBuf::from_path_buf(path.to_owned()).map_err(|path| MintError::NotUtf8 { path })
}

/// What one mint asks for.
#[derive(Debug, Clone, Copy)]
pub struct MintRequest<'a> {
    pub program: &'a Utf8Path,
    /// Passed to the mint as its data root. None removes an inherited one, so the program's own
    /// default root is used and never a root left in the caller's shell.
    pub data_dir: Option<&'a Utf8Path>,
    pub cwd: &'a Path,
    pub ceiling: &'a str,
    pub channel: &'a str,
    pub server_name: &'a str,
}

/// One successful mint.
#[derive(Debug, Clone)]
pub struct Minted {
    /// The whole printed config: `{"mcpServers": {server_name: entry}}`.
    pub config: Value,
    /// The entry, as a session is started from it.
    pub server: Server,
    pub run_dir: Utf8PathBuf,
    /// The data root the entry serves, as the mint resolved it.
    pub data_root: Utf8PathBuf,
}

/// Runs `hylla policy mint` for `req` and checks what it printed. The mint must finish by
/// `deadline`; one that has not is killed, with anything it started.
pub fn mint(req: MintRequest<'_>, deadline: Instant) -> Result<Minted, MintError> {
    let left = deadline.saturating_duration_since(Instant::now());
    let mut command = Command::new(req.program);
    command
        .args(["policy", "mint", "--ceiling", req.ceiling])
        .args(["--board-channel", req.channel])
        .args(["--card-scope", "free", "--serve", "unbound"])
        .args(["--server-name", req.server_name])
        .arg("--probe-timeout-ms")
        .arg(left.as_millis().max(1).to_string())
        .current_dir(req.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    match req.data_dir {
        Some(dir) => command.env(DATA_DIR_VAR, dir),
        None => command.env_remove(DATA_DIR_VAR),
    };
    // Its own process group, so a stop on the deadline reaches the server its probe started.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let program = req.program.to_string();
    let mut child = command.spawn().map_err(|source| MintError::Spawn {
        program: program.clone(),
        source,
    })?;
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            Ok(None) => {
                kill_group(child.id());
                // The mint is already given up on; a child that exited meanwhile makes this fail
                // harmlessly.
                let _ = child.kill();
                // Reaping is best effort: a failed wait leaves nothing to act on.
                let _ = child.wait();
                return Err(MintError::Timeout { program });
            }
            Err(source) => {
                return Err(MintError::Spawn { program, source });
            }
        }
    };
    let grace = deadline
        .saturating_duration_since(Instant::now())
        .max(Duration::from_millis(100));
    let stdout = collect(&stdout, grace);
    if !status.success() {
        return Err(MintError::Refused {
            program,
            code: status.code(),
            stderr: String::from_utf8_lossy(&collect(&stderr, grace))
                .trim()
                .to_owned(),
        });
    }
    let minted = read_minted(&stdout, req)?;
    // Checked now, so every run dir the launcher records is one it can later prove its own.
    // A board name the board resolves as an older alias serves the current name and is refused
    // here: a rare edge, card compactwarn-rare-edges-2026-11-08.
    check_removable(&minted.run_dir, &minted.data_root, req.channel)?;
    Ok(minted)
}

type Drained = std::sync::mpsc::Receiver<Vec<u8>>;

/// A pipe read to its end on its own thread, so neither pipe can fill and stall the mint.
fn drain(pipe: Option<impl Read + Send + 'static>) -> Drained {
    let (tx, rx) = std::sync::mpsc::channel();
    if let Some(mut pipe) = pipe {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            // A read error ends the output early; what was read is still judged.
            let _ = pipe.read_to_end(&mut bytes);
            // The receiver may have given up; then the bytes have no reader.
            let _ = tx.send(bytes);
        });
    }
    rx
}

/// A drained pipe's bytes, or none when a process the mint left behind still holds it open.
fn collect(drained: &Drained, wait: Duration) -> Vec<u8> {
    drained.recv_timeout(wait).unwrap_or_default()
}

/// The printed config, checked to be one gated entry for `req`: the program's own canonical
/// path, the gate's argv over a record, and the data root it serves.
fn read_minted(stdout: &[u8], req: MintRequest<'_>) -> Result<Minted, MintError> {
    let printed = String::from_utf8_lossy(stdout).into_owned();
    let bad = |why: String| MintError::Output {
        why,
        stdout: printed.clone(),
    };
    let config: Value =
        serde_json::from_slice(stdout).map_err(|e| bad(format!("it is not JSON: {e}")))?;
    let servers = config
        .get("mcpServers")
        .and_then(Value::as_object)
        .ok_or_else(|| bad("it holds no mcpServers object".into()))?;
    if servers.len() != 1 || !servers.contains_key(req.server_name) {
        return Err(bad(format!(
            "it must declare exactly the server {:?}",
            req.server_name
        )));
    }
    let entry = &servers[req.server_name];
    let command = entry
        .get("command")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("the entry has no command".into()))?;
    let canonical = std::fs::canonicalize(req.program).map_err(|source| MintError::Io {
        path: req.program.into(),
        source,
    })?;
    if Path::new(command) != canonical {
        return Err(bad(format!(
            "the entry runs {command}, not {}",
            canonical.display()
        )));
    }
    let args: Vec<String> = entry
        .get("args")
        .and_then(Value::as_array)
        .and_then(|items| {
            items
                .iter()
                .map(|a| a.as_str().map(str::to_owned))
                .collect()
        })
        .ok_or_else(|| bad("the entry's args are not strings".into()))?;
    if args.len() < 8 || args[..3] != GATE_ARGS || args[4] != DIGEST_FLAG || args[6] != "--" {
        return Err(bad(format!(
            "the entry is not `{} <record> {DIGEST_FLAG} <digest> -- <upstream>`",
            GATE_ARGS.join(" ")
        )));
    }
    let record = Utf8PathBuf::from(&args[3]);
    let run_dir = record
        .as_str()
        .strip_suffix(RECORD)
        .and_then(|dir| dir.strip_suffix('/'))
        .map(Utf8PathBuf::from)
        .ok_or_else(|| bad(format!("the record {record} is not <run dir>/{RECORD}")))?;
    let env: BTreeMap<String, String> = match entry.get("env") {
        None => BTreeMap::new(),
        Some(Value::Object(vars)) => vars
            .iter()
            .map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_owned())))
            .collect::<Option<_>>()
            .ok_or_else(|| bad("the entry's env values are not strings".into()))?,
        Some(_) => return Err(bad("the entry's env is not an object".into())),
    };
    let data_root = env
        .get(DATA_DIR_VAR)
        .map(Utf8PathBuf::from)
        .ok_or_else(|| bad(format!("the entry names no {DATA_DIR_VAR}")))?;
    if let Some(declared) = req.data_dir
        && declared != data_root
    {
        return Err(bad(format!(
            "the entry serves {data_root}, not the declared {declared}"
        )));
    }
    Ok(Minted {
        server: Server {
            command: command.to_owned(),
            args,
            env,
        },
        config,
        run_dir,
        data_root,
    })
}

/// Refuses a run dir the mint did not lay out: one not directly in `<data_root>/agent-runs/runs`
/// under a `session-` name, a link, or one holding no record. The launcher runs as the owner, so
/// a path an agent edited into its state must never name anything else to remove.
pub fn check_run_dir(run_dir: &Utf8Path, data_root: &Utf8Path) -> Result<(), MintError> {
    check_run_dir_path(run_dir, data_root)?;
    let refuse = |why: &'static str| MintError::NotARunDir {
        path: run_dir.into(),
        why,
    };
    let meta = std::fs::symlink_metadata(run_dir).map_err(|source| MintError::Io {
        path: run_dir.into(),
        source,
    })?;
    if !meta.is_dir() {
        return Err(refuse("is not a folder"));
    }
    let record = run_dir.join(RECORD);
    match std::fs::symlink_metadata(&record) {
        Ok(meta) if meta.is_file() => Ok(()),
        Ok(_) => Err(refuse("holds a record that is not a regular file")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(refuse("holds no record")),
        Err(source) => Err(MintError::Io {
            path: record.into(),
            source,
        }),
    }
}

/// The checks on the path alone, which hold whether or not it exists.
fn check_run_dir_path(run_dir: &Utf8Path, data_root: &Utf8Path) -> Result<(), MintError> {
    let refuse = |why: &'static str| MintError::NotARunDir {
        path: run_dir.into(),
        why,
    };
    let plain = |p: &Utf8Path| {
        p.is_absolute()
            && p.as_std_path()
                .components()
                .all(|c| matches!(c, Component::RootDir | Component::Normal(_)))
    };
    if !plain(run_dir) || !plain(data_root) {
        return Err(refuse("is not a plain absolute path"));
    }
    if run_dir.parent() != Some(data_root.join(RUNS_DIR).as_path()) {
        return Err(refuse("is not directly in the data root's runs folder"));
    }
    let named = run_dir
        .file_name()
        .and_then(|n| n.strip_prefix(RUN_PREFIX))
        .is_some_and(|rest| !rest.is_empty());
    if !named {
        return Err(refuse("is not named as a mint names its run dirs"));
    }
    Ok(())
}

/// Refuses a run dir whose record does not serve the board as `channel`. Every agent's mints,
/// and the hook's, share one data root, so a path that passes [`check_run_dir`] may still be
/// another session's live gate.
fn check_owner(run_dir: &Utf8Path, channel: &str) -> Result<(), MintError> {
    let record = run_dir.join(RECORD);
    let bytes = std::fs::read(&record).map_err(|source| MintError::Io {
        path: record.clone().into(),
        source,
    })?;
    let not_own = || MintError::NotOwnRunDir {
        path: run_dir.into(),
        channel: channel.to_owned(),
    };
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| not_own())?;
    // The gate replays `resolved.upstream`, so that is the server this run dir serves.
    let args = value
        .pointer("/resolved/upstream/args")
        .and_then(Value::as_array)
        .ok_or_else(not_own)?;
    let serves = args
        .windows(2)
        .any(|pair| pair[0] == "--board-channel" && pair[1] == channel);
    if !serves {
        return Err(not_own());
    }
    Ok(())
}

/// Whether [`remove_run_dir`] would remove `run_dir` for `channel`: a run dir already gone needs
/// its path alone to pass; one present must be a mint's and serve `channel`.
pub fn check_removable(
    run_dir: &Utf8Path,
    data_root: &Utf8Path,
    channel: &str,
) -> Result<(), MintError> {
    match std::fs::symlink_metadata(run_dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            check_run_dir_path(run_dir, data_root)
        }
        _ => {
            check_run_dir(run_dir, data_root)?;
            check_owner(run_dir, channel)
        }
    }
}

/// Removes the run dir a mint made for `channel`, after [`check_removable`]. One already gone is
/// left so.
pub fn remove_run_dir(
    run_dir: &Utf8Path,
    data_root: &Utf8Path,
    channel: &str,
) -> Result<(), MintError> {
    check_removable(run_dir, data_root, channel)?;
    if !std::fs::exists(run_dir).map_err(|source| MintError::Io {
        path: run_dir.into(),
        source,
    })? {
        return Ok(());
    }
    std::fs::remove_dir_all(run_dir).map_err(|source| MintError::Io {
        path: run_dir.into(),
        source,
    })
}
