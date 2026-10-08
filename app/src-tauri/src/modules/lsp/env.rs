//! GUI-launched apps get a bare PATH on macOS, and servers like
//! typescript-language-server need the user's PATH themselves to find
//! `node`. Capture the login shell env once, reuse for detect and spawn.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;

#[cfg(unix)]
const CAPTURE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Empty on Windows (full user env is inherited there) or if capture failed.
pub fn server_env_overlay() -> &'static HashMap<String, String> {
    static ENV: OnceLock<HashMap<String, String>> = OnceLock::new();
    ENV.get_or_init(|| {
        #[cfg(unix)]
        {
            match capture_login_env() {
                Some(env) => env,
                None => {
                    log::warn!("lsp: login shell env capture failed, using process env");
                    HashMap::new()
                }
            }
        }
        #[cfg(windows)]
        {
            HashMap::new()
        }
    })
}

pub fn resolve_binary(command: &str) -> Option<PathBuf> {
    let command = command.trim();
    if command.is_empty() {
        return None;
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let path = server_env_overlay()
        .get("PATH")
        .cloned()
        .or_else(|| std::env::var("PATH").ok());
    which::which_in(command, path, cwd).ok()
}

#[cfg(unix)]
fn capture_login_env() -> Option<HashMap<String, String>> {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
    let mut cmd = std::process::Command::new(&shell);
    cmd.args(["-l", "-c", "/usr/bin/env -0"]);
    parse_env0(&capture_stdout(&mut cmd, None)?)
}

/// What `cmd` prints up to its end, or up to and including `until` when given, or `None` when it
/// cannot start or outlives the timeout: a shell whose startup files wait on something must not
/// hang whoever asked. `until` ends the read without waiting for the pipe to close, because a
/// background job an interactive shell's startup files launch keeps it open for its whole life.
#[cfg(unix)]
pub(crate) fn capture_stdout(
    cmd: &mut std::process::Command,
    until: Option<&'static [u8]>,
) -> Option<Vec<u8>> {
    use shared_child::SharedChild;
    use std::io::Read;
    use std::process::Stdio;
    use std::sync::mpsc;
    use std::sync::Arc;

    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    let child = Arc::new(SharedChild::spawn(cmd).ok()?);
    let mut stdout = child.take_stdout()?;
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("hylla-lsp-env-capture".into())
        .spawn(move || {
            let mut buf = Vec::with_capacity(8 * 1024);
            let mut chunk = [0u8; 8 * 1024];
            loop {
                match stdout.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
                if until.is_some_and(|end| buf.windows(end.len()).any(|w| w == end)) {
                    break;
                }
            }
            let _ = tx.send(buf);
        })
        .ok()?;

    let bytes = match rx.recv_timeout(CAPTURE_TIMEOUT) {
        Ok(b) => {
            if until.is_some() {
                // WHY: the shell may still be running its logout files; what was asked is read.
                let _ = child.kill();
            }
            let _ = child.wait();
            b
        }
        Err(_) => {
            log::warn!("shell env capture timed out after {CAPTURE_TIMEOUT:?}");
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
    };
    Some(bytes)
}

/// `env -0` output as a map; `None` when it holds no variable.
#[cfg(unix)]
pub(crate) fn parse_env0(bytes: &[u8]) -> Option<HashMap<String, String>> {
    let env = env0_pairs(bytes);
    if env.is_empty() {
        return None;
    }
    Some(env)
}

/// `NAME=value` records separated by NULs, as `env -0` prints them, as a map. Empty when there
/// are none: a filtered print may rightly hold no variable.
#[cfg(unix)]
pub(crate) fn env0_pairs(bytes: &[u8]) -> HashMap<String, String> {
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn resolve_binary_finds_sh() {
        let p = resolve_binary("sh").expect("sh must resolve");
        assert!(p.is_absolute());
    }

    #[test]
    fn resolve_binary_rejects_empty_and_missing() {
        assert!(resolve_binary("").is_none());
        assert!(resolve_binary("   ").is_none());
        assert!(resolve_binary("hylla-definitely-not-a-real-binary").is_none());
    }
}
