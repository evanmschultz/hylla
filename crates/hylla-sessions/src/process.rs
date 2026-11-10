//! What the system says about a terminal's processes: which one has the
//! terminal's foreground, what it is called and which folder it is in. A
//! session is listed by these, so a person can tell two terminals apart and
//! close the right one. Each answer is `None` when the system will not say,
//! never a guess.

use std::os::fd::RawFd;

/// The process group in the foreground of the terminal whose master is `fd`:
/// the program a person at the terminal is talking to, or the shell itself
/// at a prompt.
pub(crate) fn foreground(fd: RawFd) -> Option<u32> {
    // SAFETY: tcgetpgrp takes a descriptor and no pointers; a descriptor that
    // is closed or no terminal is an error return, not undefined behaviour.
    let group = unsafe { libc::tcgetpgrp(fd) };
    u32::try_from(group).ok().filter(|&g| g > 0)
}

/// The command process `pid` was started as: the last part of its first
/// argument, as the person typed it, with a login shell's leading `-` taken
/// off. Its own name is the fallback. A program's name can be something else
/// entirely (Claude Code's is its version number), and the person never typed
/// that.
pub(crate) fn command(pid: u32) -> Option<String> {
    first_argument(pid)
        .map(|arg| {
            let base = arg.rsplit('/').next().unwrap_or(&arg);
            base.trim_start_matches('-').to_owned()
        })
        .filter(|c| !c.is_empty())
        .or_else(|| name(pid))
}

#[cfg(target_os = "macos")]
fn first_argument(pid: u32) -> Option<String> {
    let pid = libc::c_int::try_from(pid).ok()?;
    let mut mib = [libc::CTL_KERN, libc::KERN_ARGMAX];
    let mut max: libc::c_int = 0;
    let mut len = std::mem::size_of::<libc::c_int>();
    // SAFETY: both pointers are to live locals of the sizes given.
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            2,
            (&raw mut max).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return None;
    }
    let mut buf = vec![0u8; usize::try_from(max).ok()?];
    let mut size = buf.len();
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    // SAFETY: the buffer is live, writable and `size` bytes long.
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            buf.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return None;
    }
    // argc, the executable's path, padding NULs, then argv.
    let args = buf.get(std::mem::size_of::<libc::c_int>()..size)?;
    let path_end = args.iter().position(|&b| b == 0)?;
    let rest = &args[path_end..];
    let start = rest.iter().position(|&b| b != 0)?;
    let rest = &rest[start..];
    let end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
    String::from_utf8(rest[..end].to_vec()).ok()
}

#[cfg(target_os = "linux")]
fn first_argument(pid: u32) -> Option<String> {
    let cmdline = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let end = cmdline
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(cmdline.len());
    String::from_utf8(cmdline[..end].to_vec()).ok()
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn first_argument(_pid: u32) -> Option<String> {
    None
}

/// The short name the system gives process `pid`, as `ps -o comm` shows it.
#[cfg(target_os = "macos")]
pub(crate) fn name(pid: u32) -> Option<String> {
    let pid = libc::c_int::try_from(pid).ok()?;
    let mut buf = [0u8; 4 * libc::MAXCOMLEN];
    let size = u32::try_from(buf.len()).ok()?;
    // SAFETY: the buffer is live, writable and `size` bytes long.
    let got = unsafe { libc::proc_name(pid, buf.as_mut_ptr().cast(), size) };
    let got = usize::try_from(got).ok().filter(|&n| n > 0)?;
    String::from_utf8(buf[..got].to_vec()).ok()
}

#[cfg(target_os = "linux")]
pub(crate) fn name(pid: u32) -> Option<String> {
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    Some(comm.trim_end_matches('\n').to_owned()).filter(|n| !n.is_empty())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn name(_pid: u32) -> Option<String> {
    None
}

/// The folder process `pid` is in now.
#[cfg(target_os = "macos")]
pub(crate) fn folder(pid: u32) -> Option<String> {
    let pid = libc::c_int::try_from(pid).ok()?;
    let size = libc::c_int::try_from(std::mem::size_of::<libc::proc_vnodepathinfo>()).ok()?;
    // SAFETY: an all-zero proc_vnodepathinfo is a valid value of a C struct
    // of integers and byte arrays; proc_pidinfo fills at most `size` bytes.
    let mut info: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    // SAFETY: the buffer is live, writable and exactly `size` bytes long.
    let got = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            (&raw mut info).cast(),
            size,
        )
    };
    if got != size {
        return None;
    }
    let path = info.pvi_cdir.vip_path.as_flattened();
    let end = path.iter().position(|c| *c == 0)?;
    let bytes: Vec<u8> = path[..end].iter().map(|c| c.to_ne_bytes()[0]).collect();
    String::from_utf8(bytes).ok().filter(|p| !p.is_empty())
}

#[cfg(target_os = "linux")]
pub(crate) fn folder(pid: u32) -> Option<String> {
    std::fs::read_link(format!("/proc/{pid}/cwd"))
        .ok()?
        .to_str()
        .map(str::to_owned)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn folder(_pid: u32) -> Option<String> {
    None
}

/// A terminal session's members captured before its shell is hung up.
/// The original members pin the session id while its remaining jobs end.
pub struct ClosingSession {
    sid: u32,
    members: Vec<u32>,
}

impl ClosingSession {
    /// Capture before hanging up the terminal, while its session is still owned.
    pub fn capture(sid: u32) -> Self {
        Self {
            sid,
            members: session_members(sid),
        }
    }

    /// End jobs still in this session after the caller's declared grace.
    /// A session with no original member left is never signalled.
    pub fn end_after(self, name: &str, grace: std::time::Duration) -> std::io::Result<()> {
        let Self { sid, members } = self;
        // SAFETY: getsid(0) takes no pointers and names this process.
        let own = unsafe { libc::getsid(0) };
        if sid <= 1 || i64::from(sid) == i64::from(own) || members.is_empty() {
            return Ok(());
        }
        let session = name.to_owned();
        std::thread::Builder::new()
            .name(format!("hylla-sessions-end-{sid}"))
            .spawn(move || {
                std::thread::sleep(grace);
                let left = session_members(sid);
                if !left.iter().any(|pid| members.contains(pid)) {
                    return;
                }
                // A killed process can remain listed until reaped. Forks made
                // between listing and kill require another bounded round.
                let mut killed = std::collections::HashSet::new();
                for _ in 0..KILL_ROUNDS {
                    let fresh: Vec<u32> = session_members(sid)
                        .into_iter()
                        .filter(|pid| !killed.contains(pid))
                        .collect();
                    if fresh.is_empty() {
                        break;
                    }
                    for pid in fresh {
                        // Recheck at the signal so a reused pid in another
                        // session is never a target.
                        if session_of(pid) == Some(sid)
                            // SAFETY: kill(2) on a pid in this terminal's session.
                            && unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) } == 0
                        {
                            killed.insert(pid);
                        }
                    }
                }
                crate::daemon::log!(
                    "hylla-sessions: {session}: killed {} process(es) left after its hang-up",
                    killed.len()
                );
            })
            .map(|_| ())
    }
}

// A process that keeps forking must not hold the close worker forever.
const KILL_ROUNDS: usize = 8;

/// Every process in session `sid` now, as the system lists them; empty where
/// it will not say.
pub(crate) fn session_members(sid: u32) -> Vec<u32> {
    all_pids()
        .into_iter()
        .filter(|&pid| session_of(pid) == Some(sid))
        .collect()
}

/// The session process `pid` is in; `None` once it is gone.
pub(crate) fn session_of(pid: u32) -> Option<u32> {
    let pid = libc::pid_t::try_from(pid).ok()?;
    // SAFETY: getsid takes a pid and no pointers.
    u32::try_from(unsafe { libc::getsid(pid) }).ok()
}

#[cfg(target_os = "macos")]
fn all_pids() -> Vec<u32> {
    // SAFETY: a null buffer of size 0 only asks how many pids there are.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    let Ok(count) = usize::try_from(count) else {
        return Vec::new();
    };
    // Room for processes started between the two calls.
    let mut pids: Vec<libc::c_int> = vec![0; count + count / 4 + 16];
    let Ok(bytes) = libc::c_int::try_from(pids.len() * std::mem::size_of::<libc::c_int>()) else {
        return Vec::new();
    };
    // SAFETY: the buffer is live, writable and `bytes` long.
    let got = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
    let Ok(got) = usize::try_from(got) else {
        return Vec::new();
    };
    pids.truncate(got.min(pids.len()));
    pids.into_iter()
        .filter_map(|p| u32::try_from(p).ok())
        .collect()
}

#[cfg(target_os = "linux")]
fn all_pids() -> Vec<u32> {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok())
        .collect()
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn all_pids() -> Vec<u32> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_keeps_the_declared_grace_and_requires_an_original_member() {
        use std::os::unix::process::CommandExt;
        use std::time::{Duration, Instant};

        let mut command = std::process::Command::new("/bin/sleep");
        command.arg("30");
        // SAFETY: setsid is async-signal-safe and touches no memory.
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = command.spawn().unwrap();
        let sid = child.id();
        // A snapshot whose original member is gone cannot authorize a kill,
        // even when the session being scanned has a live process.
        ClosingSession {
            sid,
            members: vec![i32::MAX as u32],
        }
        .end_after("no-original-member", Duration::ZERO)
        .unwrap();
        std::thread::sleep(Duration::from_millis(30));
        let without_anchor = child.try_wait().unwrap();
        let grace = Duration::from_millis(150);
        ClosingSession::capture(sid)
            .end_after("declared-grace", grace)
            .unwrap();
        std::thread::sleep(grace / 3);
        let before_grace = child.try_wait().unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let after_grace = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break Some(status);
            }
            if Instant::now() >= deadline {
                break None;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        // Reap our exact child even if the close worker did not end it.
        if after_grace.is_none() {
            child.kill().unwrap();
            child.wait().unwrap();
        }
        assert!(without_anchor.is_none(), "an unpinned session was killed");
        assert!(before_grace.is_none(), "the declared grace was not kept");
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(after_grace.and_then(|s| s.signal()), Some(libc::SIGKILL));
    }

    /// A child that made a session of its own is listed in it, and nothing
    /// else is: not this test, which is in another.
    #[test]
    fn a_sessions_members_are_listed_and_no_one_else() {
        use std::os::unix::process::CommandExt;
        let mut command = std::process::Command::new("/bin/sleep");
        command.arg("30");
        // SAFETY: setsid is async-signal-safe and touches no memory.
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = command.spawn().unwrap();
        let sid = child.id();
        assert_eq!(session_of(sid), Some(sid));
        assert_eq!(session_members(sid), [sid]);
        let mine = session_of(std::process::id()).expect("this test's session");
        assert!(session_members(mine).contains(&std::process::id()));
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(session_members(sid), Vec::<u32>::new());
        assert_eq!(session_of(i32::MAX as u32), None);
    }

    /// This test's own process, which the system describes: a name, and the
    /// folder it runs in. A pid with no process reads as unknown.
    #[test]
    fn a_live_process_is_named_and_placed_and_a_missing_one_is_unknown() {
        let me = std::process::id();
        let here = std::env::current_dir().unwrap();
        assert_eq!(
            folder(me).map(std::path::PathBuf::from),
            Some(here.canonicalize().unwrap())
        );
        let exe = std::env::current_exe().unwrap();
        let file = exe.file_name().unwrap().to_str().unwrap();
        let named = name(me).expect("a name");
        assert!(file.starts_with(&named), "{named} is not {file}'s start");
        // pid_t is 32-bit and no system hands out its largest value.
        assert_eq!(name(i32::MAX as u32), None);
        assert_eq!(command(i32::MAX as u32), None);
        assert_eq!(folder(i32::MAX as u32), None);
    }

    /// A program started under a name of its own is listed by that name, as
    /// typed, and never by the file it runs: `sleep` run through a link
    /// called `nap` is `nap`, and a login shell's `-zsh` is `zsh`.
    #[test]
    fn a_command_is_what_was_typed_not_the_file_it_runs() {
        use std::os::unix::process::CommandExt;
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("nap");
        let sleep = ["/bin/sleep", "/usr/bin/sleep"]
            .into_iter()
            .find(|p| std::path::Path::new(p).is_file())
            .expect("a sleep");
        std::os::unix::fs::symlink(sleep, &link).unwrap();
        let mut typed = std::process::Command::new(&link).arg("30").spawn().unwrap();
        let mut login = std::process::Command::new(sleep)
            .arg0("-zsh")
            .arg("30")
            .spawn()
            .unwrap();
        // The exec has to land before the arguments are the new program's.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut seen = (None, None);
        while std::time::Instant::now() < deadline {
            seen = (command(typed.id()), command(login.id()));
            if seen == (Some("nap".into()), Some("zsh".into())) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let _ = typed.kill();
        let _ = login.kill();
        let _ = typed.wait();
        let _ = login.wait();
        assert_eq!(seen, (Some("nap".into()), Some("zsh".into())));
    }
}
