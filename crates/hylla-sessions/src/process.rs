//! What the system says about a terminal's processes: which one has the
//! terminal's foreground, what it is called and which folder it is in. A
//! session is listed by these, so a person can tell two terminals apart and
//! close the right one. Each answer is `None` when the system will not say,
//! never a guess.

use std::os::fd::RawFd;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, TryLockError};

use crate::exits::{Probe, ProbeState};
use crate::proto::Exited;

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
/// The original instances pin the session id while its remaining jobs end.
pub struct ClosingSession {
    sid: u32,
    members: Vec<(u32, Pin)>,
    /// Members no instance could be read for at capture.
    unpinned: Vec<u32>,
    /// Why nothing was captured: the caller could not show that `sid` was
    /// still its terminal's session.
    unowned: Option<&'static str>,
    /// The shell's reap, held off from the capture until the rounds end.
    /// While it holds, the shell holds its pid, so `sid` names no other
    /// session, and every member is read afresh with no original to vouch.
    held: Option<Held>,
}

impl ClosingSession {
    /// Captures session `sid` before the hang-up, while `owner` shows that
    /// its leader, the shell, is not reaped, and holds the reap off until the
    /// close's rounds end. `owner` is the lock the reap takes, and `hold`
    /// is what the reap waits on under it. An unreaped shell holds its pid,
    /// so no other session can take the number `sid` while the hold lasts.
    /// The lock is never waited for: busy, or showing the shell reaped,
    /// nothing is captured and nothing is held. `release` lets the reap go;
    /// it runs once, when this capture is dropped.
    fn capture_holding<G>(
        sid: u32,
        owner: &Mutex<G>,
        unreaped: impl FnOnce(&G) -> bool,
        hold: &ReapHold,
        release: impl FnOnce() + Send + 'static,
    ) -> Self {
        let mut taken = false;
        let mut session = Self::held(
            sid,
            under_lock(owner, |state| {
                let open = unreaped(state);
                if open {
                    hold.take();
                    taken = true;
                }
                open
            }),
        );
        if taken {
            session.held = Some(Held(Some(Box::new(release))));
        }
        session
    }

    /// Captures session `sid` before the hang-up, while `probe`, set on its
    /// leader once that was shown to be the shell, finds no exit both before
    /// and after the scan. The exit is posted before the pid can be freed,
    /// so no other session can take the number `sid` in between. Exited, or
    /// unknown, nothing is captured.
    pub(crate) fn capture_watched(sid: u32, probe: &impl Probe) -> Self {
        Self::held(sid, between_polls(probe))
    }

    fn held(sid: u32, hold: impl FnOnce(&mut dyn FnMut()) -> Result<(), &'static str>) -> Self {
        match capture_with(sid, hold, &|| session_members(sid), &pin_of, &session_of) {
            Ok((members, unpinned)) => Self {
                sid,
                members,
                unpinned,
                unowned: None,
                held: None,
            },
            Err(why) => Self::unowned(sid, why),
        }
    }

    /// Nothing captured: the caller cannot show `sid` is still its own.
    pub(crate) fn unowned(sid: u32, why: &'static str) -> Self {
        Self {
            sid,
            members: Vec::new(),
            unpinned: Vec::new(),
            unowned: Some(why),
            held: None,
        }
    }

    /// How many members were captured, and why none could be.
    #[cfg(test)]
    pub(crate) fn captured(&self) -> (usize, Option<&'static str>) {
        (self.members.len(), self.unowned)
    }

    /// End jobs still in this session after the caller's declared grace.
    /// With the shell's reap held, the session is the terminal's for the
    /// whole of the rounds, so each member is read afresh: a job that exec'd
    /// in the grace is still ended. Without it, nothing is signalled unless
    /// an original instance shows the session is still this terminal's: its
    /// number may since name a stranger's session, and a session whose every
    /// original exited or exec'd in the grace is not ended.
    pub fn end_after(self, name: &str, grace: std::time::Duration) -> std::io::Result<()> {
        let Self {
            sid,
            members,
            unpinned,
            unowned,
            held,
        } = self;
        // SAFETY: getsid(0) takes no pointers and names this process.
        let own = unsafe { libc::getsid(0) };
        if sid <= 1 || i64::from(sid) == i64::from(own) {
            return Ok(());
        }
        if let Some(why) = unowned {
            crate::daemon::log!(
                "hylla-sessions: {name}: nothing ended after its hang-up; no original process \
                 was captured, as {why}"
            );
            return Ok(());
        }
        // Held rounds read every member afresh, so they need no original.
        if members.is_empty() && held.is_none() {
            if !unpinned.is_empty() {
                crate::daemon::log!(
                    "hylla-sessions: {name}: no member of its session could be pinned to one \
                     instance, so none is ended: pids {unpinned:?}"
                );
            }
            return Ok(());
        }
        let session = name.to_owned();
        std::thread::Builder::new()
            .name(format!("hylla-sessions-end-{sid}"))
            .spawn(move || {
                std::thread::sleep(grace);
                let rounds = end_rounds_proven(
                    sid,
                    &members,
                    held.is_some(),
                    &|| session_members(sid),
                    &pin_of,
                    &session_of,
                    &|pid| crate::pty::exited_unreaped_once_gone(pid).is_some(),
                    &mut kill_pinned,
                );
                // The rounds are over: the shell may be reaped now.
                drop(held);
                // Every original exited in the grace: nothing was listed,
                // and nothing could be shown to be this terminal's. Said, so
                // a process left behind is never silent.
                if rounds.lost && rounds.ended.is_empty() && rounds.left.is_empty() {
                    crate::daemon::log!(
                        "hylla-sessions: {session}: nothing ended after its hang-up; no \
                         original process was left to prove the session was still the terminal's"
                    );
                    return;
                }
                crate::daemon::log!(
                    "hylla-sessions: {session}: killed {} process(es) left after its hang-up; \
                     one forked as the last of them was killed is not seen and runs on",
                    rounds.ended.len()
                );
                if rounds.lost {
                    crate::daemon::log!(
                        "hylla-sessions: {session}: no original process was left to show its \
                         session was still the terminal's, so {} listed process(es) were left \
                         running: pids {:?}",
                        rounds.left.len(),
                        rounds.left
                    );
                } else if !rounds.left.is_empty() {
                    crate::daemon::log!(
                        "hylla-sessions: {session}: left {} process(es) running that could \
                         not be pinned to one instance: pids {:?}",
                        rounds.left.len(),
                        rounds.left
                    );
                }
                if let Some((pid, e)) = rounds.refused.first() {
                    crate::daemon::log!(
                        "hylla-sessions: {session}: the system refused to end {} process(es), \
                         pid {pid} first: {e}",
                        rounds.refused.len()
                    );
                }
            })
            .map(|_| ())
    }
}

/// Keeps a child shell's reap off while a close ends its session. The count
/// changes only under the lock the reap takes, and the reap waits on it under
/// that lock, so a capture that took a hold is never overtaken by the reap.
#[derive(Default)]
struct ReapHold {
    holds: AtomicUsize,
    released: Condvar,
}

impl ReapHold {
    /// Waits, with the reap's lock held as `held`, until no close holds the
    /// reap. The wait lets go of the lock, so a read of the status still
    /// goes on meanwhile.
    fn wait<'a, G>(&self, mut held: MutexGuard<'a, G>) -> MutexGuard<'a, G> {
        while self.holds.load(Ordering::Acquire) > 0 {
            held = self
                .released
                .wait(held)
                .unwrap_or_else(PoisonError::into_inner);
        }
        held
    }

    /// One more close holds the reap. The caller holds the reap's lock.
    fn take(&self) {
        self.holds.fetch_add(1, Ordering::AcqRel);
    }

    /// One close lets the reap go, under `owner`, the reap's lock.
    fn release<G>(&self, owner: &Mutex<G>) {
        let held = owner.lock().unwrap_or_else(PoisonError::into_inner);
        self.holds.fetch_sub(1, Ordering::AcqRel);
        drop(held);
        self.released.notify_all();
    }
}

/// A close's hold on its shell's reap; dropped, it lets the reap go.
struct Held(Option<Box<dyn FnOnce() + Send>>);

impl Drop for Held {
    fn drop(&mut self) {
        if let Some(release) = self.0.take() {
            release();
        }
    }
}

/// How long a reap whose child has not exited waits before it asks again.
/// Only a reap whose wait for the exit failed ever waits.
const REAP_RECHECK: std::time::Duration = std::time::Duration::from_millis(50);

/// Waits for child `pid` to exit and reads its status, leaving it unreaped:
/// the exit can be told at once while a close still holds the reap. `None`
/// when the wait or the read failed; the reap then gives the status. Pid 0
/// names no child, and a watch on it never ends.
pub fn wait_exit_unreaped(pid: u32) -> Option<Exited> {
    if pid == 0 {
        return None;
    }
    if let Err(e) = crate::pty::wait_exited(pid) {
        crate::daemon::log!("hylla-sessions: waiting on pid {pid}: {e}");
        return None;
    }
    let exited = crate::pty::exited_unreaped_once_gone(pid);
    if exited.is_none() {
        crate::daemon::log!(
            "hylla-sessions: pid {pid} exited, but its status cannot be read before its reap"
        );
    }
    exited
}

/// The reap of a shell this process started and waits on itself. Until it
/// is reaped, the shell's pid, and so its session id, names nobody else, so
/// a close captures the session only before the reap, and holds the reap
/// off until it has ended what the hang-up left. The exit itself is read
/// without the reap ([`wait_exit_unreaped`]), so the hold never delays it.
#[derive(Default)]
pub struct Reaping {
    /// True once the shell is reaped. Its lock is held only for a moment:
    /// never across a wait for the shell.
    reaped: Mutex<bool>,
    hold: ReapHold,
}

impl Reaping {
    fn lock(&self) -> MutexGuard<'_, bool> {
        self.reaped.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reaps the shell with `try_reap` once no close holds the reap.
    /// `try_reap` must not block: it reaps and gives the status once the
    /// shell has exited, and `None` while it runs, when it is asked again a
    /// moment later. So the reap's lock is never held for the shell's life,
    /// and a signal waiting on it is never held up.
    pub fn reap<R>(&self, mut try_reap: impl FnMut() -> Option<R>) -> R {
        loop {
            let mut reaped = self.hold.wait(self.lock());
            if let Some(out) = try_reap() {
                *reaped = true;
                return out;
            }
            drop(reaped);
            std::thread::sleep(REAP_RECHECK);
        }
    }

    /// Runs `signal` only while the shell is not reaped, under the reap's
    /// lock, so its pid names the shell for the whole of it. After the reap
    /// nothing runs and `None` comes back: the pid may name a stranger.
    pub fn while_unreaped<R>(&self, signal: impl FnOnce() -> R) -> Option<R> {
        let reaped = self.lock();
        (!*reaped).then(signal)
    }

    /// As [`Self::while_unreaped`], but the lock is never waited for: busy,
    /// it reads as reaped, and nothing runs.
    pub(crate) fn try_while_unreaped<R>(&self, read: impl FnOnce() -> R) -> Option<R> {
        let reaped = match self.reaped.try_lock() {
            Ok(reaped) => reaped,
            Err(TryLockError::Poisoned(reaped)) => reaped.into_inner(),
            Err(TryLockError::WouldBlock) => return None,
        };
        (!*reaped).then(read)
    }

    /// The reap's lock, held by a test to stand in for a reap under way.
    #[cfg(test)]
    pub(crate) fn reap_lock(&self) -> MutexGuard<'_, bool> {
        self.lock()
    }

    /// Whether the shell has been reaped.
    #[cfg(test)]
    pub(crate) fn is_reaped(&self) -> bool {
        *self.lock()
    }

    /// Captures shell `pid`'s session before the hang-up, while it is not
    /// reaped, and holds its reap off until the close has ended the session.
    /// Its reap busy, or done: nothing is captured, and the close says so.
    pub fn capture(self: &Arc<Self>, pid: u32) -> ClosingSession {
        let owner = self.clone();
        ClosingSession::capture_holding(
            pid,
            &self.reaped,
            |reaped| !*reaped,
            &self.hold,
            move || owner.hold.release(&owner.reaped),
        )
    }
}

/// Why a capture under an exit probe kept nothing: its exit was seen.
pub(crate) const SHELL_EXITED: &str = "its shell has exited";
/// Why a capture under an exit probe kept nothing: its watch failed.
pub(crate) const EXIT_UNKNOWN: &str = "this daemon cannot tell whether its shell has exited";

/// Runs a scan only while `owner` is held and shows the leader unreaped.
/// The lock is never waited for.
fn under_lock<G>(
    owner: &Mutex<G>,
    unreaped: impl FnOnce(&G) -> bool,
) -> impl FnOnce(&mut dyn FnMut()) -> Result<(), &'static str> {
    move |scan| {
        let held = match owner.try_lock() {
            Ok(held) => held,
            Err(TryLockError::Poisoned(held)) => held.into_inner(),
            Err(TryLockError::WouldBlock) => {
                return Err("the lock its shell's reap takes was busy");
            }
        };
        if !unreaped(&*held) {
            return Err("its shell was already reaped");
        }
        scan();
        drop(held);
        Ok(())
    }
}

/// Runs a scan between two polls of `probe` and keeps it only if both find
/// the leader not exited. The second poll is what proves the scan.
fn between_polls(probe: &impl Probe) -> impl FnOnce(&mut dyn FnMut()) -> Result<(), &'static str> {
    let running = |state: ProbeState| match state {
        ProbeState::Running => Ok(()),
        ProbeState::Exited => Err(SHELL_EXITED),
        ProbeState::Unknown(_) => Err(EXIT_UNKNOWN),
    };
    move |scan| {
        running(probe.poll())?;
        scan();
        running(probe.poll())
    }
}

/// A capture's members with their instances and its pids with none, or why
/// nothing was kept.
type Captured<T> = Result<(Vec<(u32, T)>, Vec<u32>), &'static str>;

/// Session `sid`'s members and its pids with no readable instance, read
/// inside `hold`, which runs the scan only while it shows the leader still
/// holds its pid, and says so after. `Err` says why nothing was kept.
fn capture_with<T: Eq>(
    sid: u32,
    hold: impl FnOnce(&mut dyn FnMut()) -> Result<(), &'static str>,
    list: &dyn Fn() -> Vec<u32>,
    pin: &dyn Fn(u32) -> Option<T>,
    session: &dyn Fn(u32) -> Option<u32>,
) -> Captured<T> {
    let mut members = Vec::new();
    let mut unpinned = Vec::new();
    hold(&mut || {
        for pid in list() {
            match read_member(pid, sid, pin, session) {
                Read::Member(instance) => members.push((pid, instance)),
                Read::Unpinned => unpinned.push(pid),
                Read::Absent | Read::Replaced => {}
            }
        }
    })?;
    Ok((members, unpinned))
}

// A process that keeps forking must not hold the close worker forever.
const KILL_ROUNDS: usize = 8;

/// The instance a signal is bound to: the kernel's audit token, so a pid that
/// now names a stranger is refused by the kernel itself.
#[cfg(target_os = "macos")]
type Pin = crate::instance::Token;

#[cfg(target_os = "macos")]
fn pin_of(pid: u32) -> Option<Pin> {
    crate::instance::token_of(pid)
}

#[cfg(target_os = "macos")]
fn kill_pinned(pin: &Pin) -> std::io::Result<bool> {
    crate::instance::signal(pin, libc::SIGKILL)
}

/// The words of the kernel's token for the process `pid` names now, as a
/// handover carries them; `None` where the system will not say.
#[cfg(target_os = "macos")]
pub(crate) fn token_words(pid: u32) -> Option<[u32; 8]> {
    crate::instance::token_of(pid).map(|token| token.words())
}

/// No instance token here, so no shell is ever carried as its own.
#[cfg(not(target_os = "macos"))]
pub(crate) fn token_words(_pid: u32) -> Option<[u32; 8]> {
    None
}

/// No instance pin here yet: the pid itself, so this signals by number as it
/// always has, between a session check and the kill. An anchor here is a pid
/// in the session, not one instance: a reused pid in a reused session id
/// passes it. A pidfd would close both.
#[cfg(not(target_os = "macos"))]
type Pin = u32;

#[cfg(not(target_os = "macos"))]
fn pin_of(pid: u32) -> Option<Pin> {
    Some(pid)
}

#[cfg(not(target_os = "macos"))]
fn kill_pinned(pid: &Pin) -> std::io::Result<bool> {
    let pid = libc::pid_t::try_from(*pid).map_err(std::io::Error::other)?;
    // SAFETY: kill(2) takes a pid and a signal number and no pointers.
    if unsafe { libc::kill(pid, libc::SIGKILL) } == 0 {
        return Ok(true);
    }
    let e = std::io::Error::last_os_error();
    if e.raw_os_error() == Some(libc::ESRCH) {
        Ok(false)
    } else {
        Err(e)
    }
}

/// What the system says about one listed pid, as one instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Read<T> {
    /// The same instance before and after its session was read, and that
    /// session is the one asked about.
    Member(T),
    /// Gone, or in another session.
    Absent,
    /// A new instance on the pid between the two reads: an exec, or a new
    /// process. The next round reads it again.
    Replaced,
    /// In the session, but no instance could be read for it.
    Unpinned,
}

/// Reads `pid`'s instance, then its session, then its instance again. Equal
/// instances mean the session read was about that same instance.
fn read_member<T: Eq>(
    pid: u32,
    sid: u32,
    pin: &dyn Fn(u32) -> Option<T>,
    session: &dyn Fn(u32) -> Option<u32>,
) -> Read<T> {
    let unpinned = || {
        if session(pid) == Some(sid) {
            Read::Unpinned
        } else {
            Read::Absent
        }
    };
    let Some(before) = pin(pid) else {
        return unpinned();
    };
    if session(pid) != Some(sid) {
        return Read::Absent;
    }
    match pin(pid) {
        Some(after) if after == before => Read::Member(before),
        Some(_) => Read::Replaced,
        None => unpinned(),
    }
}

/// The original instance that shows session `sid` is still the terminal's.
///
/// A process cannot join a session it is not in; it can only leave by making
/// a new one. A session id is not handed out again while the session has a
/// member. So when one original instance reads as itself and in `sid` both
/// before and after another pid is read, `sid` named the original session
/// the whole time, and a pid read as a member in between was in it.
struct Owner<'a, T> {
    sid: u32,
    /// The instances captured before the hang-up, while the session was
    /// still owned.
    originals: &'a [(u32, T)],
    /// The next original to try. One that failed a check is not tried
    /// again: it is gone, out of the session for good, or unreadable, and
    /// an unreadable one fails closed.
    next: usize,
    anchor: Option<(u32, T)>,
    /// The leader's reap is held for the whole of the rounds: `sid` is the
    /// terminal's throughout, with no anchor needed.
    held: bool,
    pin: &'a dyn Fn(u32) -> Option<T>,
    session: &'a dyn Fn(u32) -> Option<u32>,
}

impl<T: Copy + Eq + std::hash::Hash> Owner<'_, T> {
    fn still_original(&self, (pid, original): (u32, T)) -> bool {
        read_member(pid, self.sid, self.pin, self.session) == Read::Member(original)
    }

    /// The anchor is still the same instance, in `sid`, or the reap is held.
    fn holds(&self) -> bool {
        self.held || self.anchor.is_some_and(|a| self.still_original(a))
    }

    /// Takes the next original still the same instance in `sid`. One
    /// already signalled is skipped: it is ending. False when none is left.
    fn reanchor(&mut self, ended: &std::collections::HashSet<T>) -> bool {
        self.anchor = None;
        if self.held {
            return true;
        }
        while let Some(&original) = self.originals.get(self.next) {
            self.next += 1;
            if !ended.contains(&original.1) && self.still_original(original) {
                self.anchor = Some(original);
                return true;
            }
        }
        false
    }

    /// Reads `pid` between two checks of the anchor. A failed second check
    /// leaves the read unproven, so it is read again under the next original.
    /// `None` once no original holds: the session can no longer be shown to
    /// be the terminal's.
    fn bracketed(&mut self, pid: u32, ended: &std::collections::HashSet<T>) -> Option<Read<T>> {
        let mut held = self.holds() || self.reanchor(ended);
        while held {
            // The anchor is ended last, never as a member.
            if self.anchor.is_some_and(|(anchor, _)| anchor == pid) {
                return Some(Read::Absent);
            }
            let read = read_member(pid, self.sid, self.pin, self.session);
            if self.holds() {
                return Some(read);
            }
            held = self.reanchor(ended);
        }
        None
    }
}

/// What the rounds of ending a session did.
#[derive(Debug)]
struct Rounds<T> {
    /// Each instance signalled, once.
    ended: Vec<T>,
    /// Pids in the session in the last round that no instance could be read
    /// for. Once ownership is lost: every pid listed in that round and not
    /// ended. They were left running.
    left: Vec<u32>,
    /// Pids whose signal the system refused in the last round, with why.
    refused: Vec<(u32, std::io::Error)>,
    /// No original was left to show `sid` was still the terminal's session,
    /// so reading and signalling stopped there.
    lost: bool,
}

/// Signals the members of session `sid` through their pinned instances while
/// one of `originals` shows the session is still the terminal's.
///
/// Each listed pid is read between two checks of the anchor, an original
/// still in `sid`, and is signalled only if it was a member in between. When
/// no original holds any more, nothing more is read or signalled, and what
/// was listed and not ended is reported as left.
///
/// Rounds are bounded: forks made between a listing and a signal are caught
/// by the next. A signalled process can stay listed until it is reaped, so an
/// instance is signalled once; a new instance on the same pid is its own.
///
/// The anchor is signalled last, through the instance captured before the
/// hang-up, and nothing is listed after it. A process forked in that last
/// instant is left running: a visible leak, never a stranger's process.
///
/// With `held`, the leader's reap is held for the whole of the rounds: then
/// `sid` cannot name a stranger's session, no original is needed or
/// signalled, and the leader itself, once `exited` says it has exited and
/// so has no instance left to read, is not reported left.
#[allow(clippy::too_many_arguments)]
fn end_rounds_proven<T: Copy + Eq + std::hash::Hash>(
    sid: u32,
    originals: &[(u32, T)],
    held: bool,
    list: &dyn Fn() -> Vec<u32>,
    pin: &dyn Fn(u32) -> Option<T>,
    session: &dyn Fn(u32) -> Option<u32>,
    exited: &dyn Fn(u32) -> bool,
    signal: &mut dyn FnMut(&T) -> std::io::Result<bool>,
) -> Rounds<T> {
    let mut ended = std::collections::HashSet::new();
    let mut ended_pids = std::collections::HashSet::new();
    let mut rounds = Rounds {
        ended: Vec::new(),
        left: Vec::new(),
        refused: Vec::new(),
        lost: false,
    };
    let mut owner = Owner {
        sid,
        originals,
        next: 0,
        anchor: None,
        held,
        pin,
        session,
    };
    // No original is left: the number may name a stranger's session now.
    if !owner.reanchor(&ended) {
        rounds.lost = true;
        return rounds;
    }
    for _ in 0..KILL_ROUNDS {
        let mut again = false;
        let mut left = Vec::new();
        let mut refused = Vec::new();
        let listed = list();
        for &pid in &listed {
            let Some(read) = owner.bracketed(pid, &ended) else {
                rounds.left = listed
                    .iter()
                    .copied()
                    .filter(|p| !ended_pids.contains(p))
                    .collect();
                rounds.refused = refused;
                rounds.lost = true;
                return rounds;
            };
            match read {
                Read::Member(instance) if ended.contains(&instance) => {}
                Read::Member(instance) => match signal(&instance) {
                    Ok(true) => {
                        ended.insert(instance);
                        ended_pids.insert(pid);
                        rounds.ended.push(instance);
                        again = true;
                    }
                    // Gone since it was read, or an exec gave it a new
                    // instance: the next round reads it again.
                    Ok(false) => again = true,
                    Err(e) => refused.push((pid, e)),
                },
                Read::Replaced => again = true,
                // A signalled process waiting to be reaped can have no
                // instance left to read; it is not left running.
                Read::Unpinned if ended_pids.contains(&pid) => {}
                // The held leader: exited, waiting on the reap the close
                // holds off.
                Read::Unpinned if held && pid == sid && exited(pid) => {}
                Read::Unpinned => left.push(pid),
                Read::Absent => {}
            }
        }
        rounds.left = left;
        rounds.refused = refused;
        if !again {
            break;
        }
    }
    // The anchor's instance was captured while the session was still owned,
    // so it is ours. The check spares a pid-based pin a number reused since.
    if let Some((pid, anchor)) = owner.anchor {
        if owner.holds() {
            match signal(&anchor) {
                Ok(true) => rounds.ended.push(anchor),
                Ok(false) => {}
                Err(e) => rounds.refused.push((pid, e)),
            }
        } else if session(pid) == Some(sid) && !rounds.left.contains(&pid) {
            // No longer its original, yet still in the number: it may run
            // on, and is said to.
            rounds.left.push(pid);
        }
    }
    rounds
}

/// The rounds with no hold on the leader's reap: only an original vouches.
#[cfg(test)]
fn end_rounds<T: Copy + Eq + std::hash::Hash>(
    sid: u32,
    originals: &[(u32, T)],
    list: &dyn Fn() -> Vec<u32>,
    pin: &dyn Fn(u32) -> Option<T>,
    session: &dyn Fn(u32) -> Option<u32>,
    signal: &mut dyn FnMut(&T) -> std::io::Result<bool>,
) -> Rounds<T> {
    end_rounds_proven(
        sid,
        originals,
        false,
        list,
        pin,
        session,
        &|_| false,
        signal,
    )
}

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
            members: vec![(i32::MAX as u32, pin_of(sid).expect("a pin"))],
            unpinned: Vec::new(),
            unowned: None,
            held: None,
        }
        .end_after("no-original-member", Duration::ZERO)
        .unwrap();
        std::thread::sleep(Duration::from_millis(30));
        let without_anchor = child.try_wait().unwrap();
        let grace = Duration::from_millis(150);
        // The child is reaped only below, so its reap reads as not reaped.
        let reaping = Arc::new(Reaping::default());
        let closing = reaping.capture(sid);
        // Taken before the call, the kill can come no sooner than grace after
        // it, and the exit can only be seen later: a slow test only widens it.
        let started = Instant::now();
        closing.end_after("declared-grace", grace).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut seen = None;
        let after_grace = loop {
            if let Some(status) = child.try_wait().unwrap() {
                seen = Some(Instant::now());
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
        if let Some(seen) = seen {
            let waited = seen - started;
            assert!(
                waited >= grace,
                "the declared grace was not kept: exit seen {waited:?} after the close began, grace {grace:?}"
            );
        }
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

    // The pinning logic, with the system's answers given by each test. An
    // instance is (pid, version), as the kernel's token names one.
    type Fake = (u32, u32);
    /// What a test does to the scripted system before one of its answers.
    type Script = Box<dyn Fn(Seen, &mut Procs)>;
    /// A scripted answer to "which session is this pid in".
    type SessionOf<'a> = &'a dyn Fn(u32) -> Option<u32>;
    const SID: u32 = 500;
    const PID: u32 = 501;
    /// The original these tests anchor on: never listed, always itself and
    /// in the session.
    const ANCHOR: u32 = 499;
    const ANCHORED: Fake = (ANCHOR, 1);
    const ORIGINALS: [(u32, Fake); 1] = [(ANCHOR, ANCHORED)];

    fn listed() -> Vec<u32> {
        vec![PID]
    }

    fn in_sid(_: u32) -> Option<u32> {
        Some(SID)
    }

    /// `pin`, but the anchor always reads as its original instance.
    fn anchor_pin(pin: impl Fn(u32) -> Option<Fake>) -> impl Fn(u32) -> Option<Fake> {
        move |pid| {
            if pid == ANCHOR {
                Some(ANCHORED)
            } else {
                pin(pid)
            }
        }
    }

    /// `session`, but the anchor is always in the session.
    fn anchor_session(session: impl Fn(u32) -> Option<u32>) -> impl Fn(u32) -> Option<u32> {
        move |pid| {
            if pid == ANCHOR {
                Some(SID)
            } else {
                session(pid)
            }
        }
    }

    /// One thing the ending code asked the scripted system.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Seen {
        /// The n-th listing, from 1.
        List(usize),
        /// The n-th read of a pid's session, from 1.
        Session(u32, usize),
    }

    /// What the scripted system was asked to do, in order.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Step {
        List,
        Signal(Fake),
    }

    /// Each live pid's instance version and session.
    type Procs = std::collections::BTreeMap<u32, (u32, u32)>;

    /// A scripted system. Before it answers a listing or a session read, the
    /// test's script may change it, so a test acts between any two
    /// observations. It records each listing and each instance signalled. A
    /// signalled instance is gone at once.
    struct World {
        procs: std::cell::RefCell<Procs>,
        script: Script,
        lists: std::cell::Cell<usize>,
        reads: std::cell::RefCell<std::collections::BTreeMap<u32, usize>>,
        steps: std::cell::RefCell<Vec<Step>>,
    }

    impl World {
        /// `procs` as (pid, version, session).
        fn new(procs: &[(u32, u32, u32)], script: impl Fn(Seen, &mut Procs) + 'static) -> Self {
            Self {
                procs: std::cell::RefCell::new(
                    procs.iter().map(|&(pid, v, s)| (pid, (v, s))).collect(),
                ),
                script: Box::new(script),
                lists: std::cell::Cell::new(0),
                reads: std::cell::RefCell::default(),
                steps: std::cell::RefCell::default(),
            }
        }

        fn list(&self) -> Vec<u32> {
            self.lists.set(self.lists.get() + 1);
            let mut procs = self.procs.borrow_mut();
            (self.script)(Seen::List(self.lists.get()), &mut procs);
            self.steps.borrow_mut().push(Step::List);
            procs
                .iter()
                .filter(|&(_, &(_, s))| s == SID)
                .map(|(&pid, _)| pid)
                .collect()
        }

        fn pin(&self, pid: u32) -> Option<Fake> {
            self.procs.borrow().get(&pid).map(|&(v, _)| (pid, v))
        }

        fn session(&self, pid: u32) -> Option<u32> {
            let n = {
                let mut reads = self.reads.borrow_mut();
                let n = reads.entry(pid).or_insert(0);
                *n += 1;
                *n
            };
            let mut procs = self.procs.borrow_mut();
            (self.script)(Seen::Session(pid, n), &mut procs);
            procs.get(&pid).map(|&(_, s)| s)
        }

        fn signal(&self, t: &Fake) -> std::io::Result<bool> {
            self.steps.borrow_mut().push(Step::Signal(*t));
            let mut procs = self.procs.borrow_mut();
            if procs.get(&t.0).is_some_and(|&(v, _)| v == t.1) {
                procs.remove(&t.0);
                Ok(true)
            } else {
                Ok(false)
            }
        }

        fn run(&self, originals: &[(u32, Fake)]) -> Rounds<Fake> {
            end_rounds(
                SID,
                originals,
                &|| self.list(),
                &|pid: u32| self.pin(pid),
                &|pid: u32| self.session(pid),
                &mut |t: &Fake| self.signal(t),
            )
        }

        fn signalled(&self) -> Vec<Fake> {
            self.steps
                .borrow()
                .iter()
                .filter_map(|s| match s {
                    Step::Signal(t) => Some(*t),
                    Step::List => None,
                })
                .collect()
        }
    }

    // Pids for the scripted tests: originals, a later member, a stranger.
    const A: u32 = 401;
    const B: u32 = 403;
    const M: u32 = 402;
    const N: u32 = 404;
    const FORK: u32 = 520;
    const STRANGER: u32 = 600;

    fn original(pid: u32) -> (u32, Fake) {
        (pid, (pid, 1))
    }

    /// The last original is gone before the first round and the session
    /// number holds a stranger: nothing is signalled. Gone already, nothing
    /// is even listed; gone at the first listing, the stranger is listed and
    /// left. Catches: an anchor checked once before the rounds, which the
    /// stranger listed after it would pass.
    #[test]
    fn a_stranger_in_the_number_before_the_first_round_is_not_signalled() {
        let gone = World::new(&[(STRANGER, 1, SID)], |_, _| {});
        let rounds = gone.run(&[original(A)]);
        assert!(rounds.lost);
        assert_eq!(gone.lists.get(), 0);
        assert!(gone.signalled().is_empty(), "{:?}", gone.signalled());

        let leaving = World::new(&[(A, 1, SID)], |seen, procs| {
            if seen == Seen::List(1) {
                procs.remove(&A);
                procs.insert(STRANGER, (1, SID));
            }
        });
        let rounds = leaving.run(&[original(A)]);
        assert!(rounds.lost);
        assert_eq!(rounds.left, [STRANGER]);
        assert!(leaving.signalled().is_empty(), "{:?}", leaving.signalled());
    }

    /// The last original exits between rounds and the number now holds a
    /// stranger: the member ended in the first round is all that is
    /// signalled. Catches: rounds that keep listing and signalling after the
    /// anchor is gone.
    #[test]
    fn a_stranger_in_the_number_between_rounds_is_not_signalled() {
        let world = World::new(&[(A, 1, SID), (M, 1, SID)], |seen, procs| {
            if seen == Seen::List(2) {
                procs.remove(&A);
                procs.insert(STRANGER, (1, SID));
            }
        });
        let rounds = world.run(&[original(A)]);
        assert!(rounds.lost);
        assert_eq!(world.signalled(), [(M, 1)]);
        assert_eq!(rounds.left, [STRANGER]);
        assert_eq!(world.lists.get(), 2);
    }

    /// The last original exits while a candidate is read, and the candidate
    /// reads as a member: it is not signalled, as its read may be about a new
    /// session on the same number. Catches: an anchor checked before a read
    /// but not after it.
    #[test]
    fn a_member_read_as_the_anchor_exits_is_not_signalled() {
        let world = World::new(&[(A, 1, SID), (STRANGER, 1, SID)], |seen, procs| {
            if seen == Seen::Session(STRANGER, 1) {
                procs.remove(&A);
            }
        });
        let rounds = world.run(&[original(A)]);
        assert!(rounds.lost);
        assert!(world.signalled().is_empty(), "{:?}", world.signalled());
        assert_eq!(rounds.left, [A, STRANGER]);
        assert_eq!(world.lists.get(), 1);
    }

    /// While the anchor holds, a member is signalled, a process forked
    /// between rounds is signalled in the next, and the anchor is signalled
    /// last, once, with nothing listed or signalled after it. Catches: the
    /// anchor ended early, which leaves the rest unprovable, or a listing
    /// after it, which could see a stranger.
    #[test]
    fn the_anchor_is_signalled_last_and_nothing_follows_it() {
        let world = World::new(&[(A, 1, SID), (M, 1, SID)], |seen, procs| {
            if seen == Seen::List(2) {
                procs.insert(FORK, (1, SID));
            }
        });
        let rounds = world.run(&[original(A)]);
        assert!(!rounds.lost);
        assert_eq!(
            *world.steps.borrow(),
            [
                Step::List,
                Step::Signal((M, 1)),
                Step::List,
                Step::Signal((FORK, 1)),
                Step::List,
                Step::Signal((A, 1)),
            ]
        );
        assert_eq!(rounds.ended, [(M, 1), (FORK, 1), (A, 1)]);
    }

    /// The first anchor exits by itself while a member is read; a second
    /// original still in the session takes over, the member is read again
    /// under it, and the rest are ended, the new anchor last. Catches: one
    /// anchor's own exit read as loss of the whole session.
    #[test]
    fn a_second_original_takes_over_when_the_anchor_exits() {
        let world = World::new(
            &[(A, 1, SID), (M, 1, SID), (B, 1, SID), (N, 1, SID)],
            |seen, procs| {
                if seen == Seen::Session(M, 1) {
                    procs.remove(&A);
                }
            },
        );
        let rounds = world.run(&[original(A), original(B)]);
        assert!(!rounds.lost);
        assert_eq!(
            *world.steps.borrow(),
            [
                Step::List,
                Step::Signal((M, 1)),
                Step::Signal((N, 1)),
                Step::List,
                Step::Signal((B, 1)),
            ]
        );
    }

    /// A pid whose instance differs between the reads around its session read
    /// is never signalled, though its session is the one closing. Catches: a
    /// session check that a pid reused after it would still pass, as a check
    /// followed by a signal to the bare number does.
    #[test]
    fn an_instance_replaced_between_its_reads_is_not_signalled() {
        let reads = std::cell::Cell::new(0);
        let pin = anchor_pin(|pid: u32| {
            reads.set(reads.get() + 1);
            Some((pid, reads.get()))
        });
        assert_eq!(read_member(PID, SID, &pin, &in_sid), Read::Replaced);
        let mut sent: Vec<Fake> = Vec::new();
        let mut signal = |t: &Fake| -> std::io::Result<bool> {
            sent.push(*t);
            Ok(true)
        };
        let rounds = end_rounds(SID, &ORIGINALS, &listed, &pin, &in_sid, &mut signal);
        // Only the anchor, last.
        assert_eq!(sent, [ANCHORED]);
        assert_eq!(rounds.ended, [ANCHORED]);
    }

    /// A pid now in another session, or in none, is never signalled. Catches:
    /// a member list trusted as of its listing, not re-read per pid.
    #[test]
    fn a_pid_out_of_the_session_is_not_signalled() {
        let pin = anchor_pin(|pid: u32| Some((pid, 1)));
        let sessions: [fn(u32) -> Option<u32>; 2] = [|_| Some(SID + 1), |_| None];
        for session in sessions {
            assert_eq!(read_member(PID, SID, &pin, &session), Read::Absent);
            let session = anchor_session(session);
            let mut sent: Vec<Fake> = Vec::new();
            let mut signal = |t: &Fake| -> std::io::Result<bool> {
                sent.push(*t);
                Ok(true)
            };
            let rounds = end_rounds(SID, &ORIGINALS, &listed, &pin, &session, &mut signal);
            assert_eq!(sent, [ANCHORED]);
            assert!(!rounds.lost);
            assert!(rounds.left.is_empty(), "{:?}", rounds.left);
        }
    }

    /// A member of the session with no readable instance is never signalled,
    /// and is reported as left running. Catches: a failed pin read as leave to
    /// signal the number, or a member dropped without a word.
    #[test]
    fn a_member_with_no_instance_is_left_and_reported() {
        let pin = anchor_pin(|_: u32| None::<Fake>);
        assert_eq!(read_member(PID, SID, &pin, &in_sid), Read::Unpinned);
        let mut sent: Vec<Fake> = Vec::new();
        let mut signal = |t: &Fake| -> std::io::Result<bool> {
            sent.push(*t);
            Ok(true)
        };
        let rounds = end_rounds(SID, &ORIGINALS, &listed, &pin, &in_sid, &mut signal);
        assert_eq!(sent, [ANCHORED]);
        assert_eq!(rounds.left, [PID]);
    }

    /// A stable member is signalled through its own instance, once, though
    /// it stays listed until reaped. Catches: a member never signalled, or
    /// signalled again each round.
    #[test]
    fn a_stable_member_is_signalled_once_through_its_instance() {
        let pin = anchor_pin(|pid: u32| Some((pid, 7)));
        assert_eq!(read_member(PID, SID, &pin, &in_sid), Read::Member((PID, 7)));
        let mut sent: Vec<Fake> = Vec::new();
        let mut signal = |t: &Fake| -> std::io::Result<bool> {
            sent.push(*t);
            Ok(true)
        };
        let rounds = end_rounds(SID, &ORIGINALS, &listed, &pin, &in_sid, &mut signal);
        assert_eq!(sent, [(PID, 7), ANCHORED]);
        assert_eq!(rounds.ended, [(PID, 7), ANCHORED]);
        assert!(rounds.left.is_empty(), "{:?}", rounds.left);
    }

    /// A signalled process still listed but with no instance left to read is
    /// not reported as left running. Catches: every close after a kill
    /// logging its own dying processes as ones it could not pin.
    #[test]
    fn a_signalled_member_awaiting_its_reaping_is_not_reported_left() {
        let alive = std::cell::Cell::new(true);
        let pin = anchor_pin(|pid: u32| alive.get().then_some((pid, 3)));
        let mut sent: Vec<Fake> = Vec::new();
        let mut signal = |t: &Fake| -> std::io::Result<bool> {
            sent.push(*t);
            alive.set(false);
            Ok(true)
        };
        let rounds = end_rounds(SID, &ORIGINALS, &listed, &pin, &in_sid, &mut signal);
        assert_eq!(sent, [(PID, 3), ANCHORED]);
        assert!(rounds.left.is_empty(), "{:?}", rounds.left);
    }

    /// A new instance on a pid already signalled, still in the session, is
    /// signalled too, through its own instance. Catches: a done-set keyed by
    /// pid, which skips the new process.
    #[test]
    fn a_new_instance_on_a_signalled_pid_is_signalled_too() {
        let version = std::cell::Cell::new(1);
        let pin = anchor_pin(|pid: u32| Some((pid, version.get())));
        let mut sent: Vec<Fake> = Vec::new();
        let mut signal = |t: &Fake| -> std::io::Result<bool> {
            sent.push(*t);
            if version.get() == 1 {
                version.set(2);
            }
            Ok(true)
        };
        let rounds = end_rounds(SID, &ORIGINALS, &listed, &pin, &in_sid, &mut signal);
        assert_eq!(sent, [(PID, 1), (PID, 2), ANCHORED]);
        assert_eq!(rounds.ended, [(PID, 1), (PID, 2), ANCHORED]);
    }

    /// A signal the system refuses is reported, not counted as ended.
    /// Catches: a refusal read as a kill.
    #[test]
    fn a_refused_signal_is_reported_not_counted() {
        let pin = anchor_pin(|pid: u32| Some((pid, 1)));
        let mut signal =
            |_: &Fake| -> std::io::Result<bool> { Err(std::io::Error::from_raw_os_error(1)) };
        let rounds = end_rounds(SID, &ORIGINALS, &listed, &pin, &in_sid, &mut signal);
        assert!(rounds.ended.is_empty(), "{:?}", rounds.ended);
        let refused: Vec<u32> = rounds.refused.iter().map(|(pid, _)| *pid).collect();
        assert_eq!(refused, [PID, ANCHOR]);
    }

    /// The session is anchored only by an original instance still in it: a
    /// new instance on an original's pid, or the original in another session,
    /// anchors nothing, and then nothing is listed or signalled. Catches: an
    /// anchor by pid, which a stranger's new session on the reused shell pid
    /// would pass.
    #[test]
    fn only_an_original_instance_anchors_the_session() {
        let lists = std::cell::Cell::new(0);
        let list = || {
            lists.set(lists.get() + 1);
            vec![PID]
        };
        let pin = |pid: u32| Some((pid, 2));
        let elsewhere = |_: u32| Some(SID + 1);
        let unowned: [(Fake, SessionOf); 2] = [((PID, 1), &in_sid), ((PID, 2), &elsewhere)];
        for (original, session) in unowned {
            let mut sent: Vec<Fake> = Vec::new();
            let mut signal = |t: &Fake| -> std::io::Result<bool> {
                sent.push(*t);
                Ok(true)
            };
            let rounds = end_rounds(SID, &[(PID, original)], &list, &pin, session, &mut signal);
            assert!(rounds.lost);
            assert!(sent.is_empty(), "{sent:?}");
        }
        assert_eq!(lists.get(), 0);
        // The control: the original itself anchors, and is ended last.
        let mut sent: Vec<Fake> = Vec::new();
        let mut signal = |t: &Fake| -> std::io::Result<bool> {
            sent.push(*t);
            Ok(true)
        };
        let rounds = end_rounds(SID, &[(PID, (PID, 2))], &list, &pin, &in_sid, &mut signal);
        assert!(!rounds.lost);
        assert_eq!(sent, [(PID, 2)]);
    }

    /// The leader's reap held, every original gone or exec'd: the members
    /// in the session now are read afresh and signalled, the exited leader
    /// is not reported left, and nothing outside the session is touched. The
    /// same world with no hold ends nothing. Catches: a held close that still
    /// asks an original to vouch, which lets a job that exec'd in the grace
    /// run on.
    #[test]
    fn with_the_reap_held_every_member_is_read_afresh_and_ended() {
        // The leader exited and has no instance to read; the job exec'd
        // (version 2); a stranger is in another session.
        let procs = [(M, 2, SID), (STRANGER, 1, SID + 1)];
        let world = World::new(&procs, |_, _| {});
        let leader_gone = |pid: u32| if pid == SID { None } else { world.pin(pid) };
        let leader_in_sid = |pid: u32| {
            if pid == SID {
                Some(SID)
            } else {
                world.session(pid)
            }
        };
        let list = || {
            let mut pids = world.list();
            pids.push(SID);
            pids
        };
        let originals = [(SID, (SID, 1)), original(M)];
        let mut signal = |t: &Fake| world.signal(t);
        let rounds = end_rounds_proven(
            SID,
            &originals,
            true,
            &list,
            &leader_gone,
            &leader_in_sid,
            &|pid| pid == SID,
            &mut signal,
        );
        assert!(!rounds.lost);
        assert_eq!(rounds.ended, [(M, 2)]);
        assert!(rounds.left.is_empty(), "{:?}", rounds.left);
        assert_eq!(world.signalled(), [(M, 2)]);
        // The control: no hold, the same world, and no original is left.
        let unheld = World::new(&procs, |_, _| {});
        let rounds = unheld.run(&originals);
        assert!(rounds.lost);
        assert!(unheld.signalled().is_empty());
    }

    /// The leader's reap held, the leader not exited and with no instance to
    /// read: it is said to be left running. Once exited it is not. Catches:
    /// a held close that takes every unpinned leader for the exited one and
    /// so never says it left a live one.
    #[test]
    fn with_the_reap_held_a_live_leader_that_cannot_be_pinned_is_reported_left() {
        for (exited, left) in [(true, Vec::new()), (false, vec![SID])] {
            let world = World::new(&[(M, 1, SID)], |_, _| {});
            let leader_unpinned = |pid: u32| if pid == SID { None } else { world.pin(pid) };
            let leader_in_sid = |pid: u32| {
                if pid == SID {
                    Some(SID)
                } else {
                    world.session(pid)
                }
            };
            let list = || {
                let mut pids = world.list();
                pids.push(SID);
                pids
            };
            let mut signal = |t: &Fake| world.signal(t);
            let rounds = end_rounds_proven(
                SID,
                &[original(M)],
                true,
                &list,
                &leader_unpinned,
                &leader_in_sid,
                &|pid| exited && pid == SID,
                &mut signal,
            );
            assert!(!rounds.lost);
            assert_eq!(rounds.ended, [(M, 1)]);
            assert_eq!(rounds.left, left, "leader exited: {exited}");
        }
    }

    /// The anchor exec's after the last round, so it no longer shows the
    /// session is the terminal's: it is not signalled, and it is said to be
    /// left running. Catches: an anchor dropped from the report when it
    /// cannot be ended.
    #[test]
    fn an_anchor_no_longer_its_original_at_the_end_is_reported_left() {
        let world = World::new(&[(A, 1, SID)], |seen, procs| {
            if seen == Seen::Session(A, 3) {
                procs.insert(A, (2, SID));
            }
        });
        let rounds = world.run(&[original(A)]);
        assert!(!rounds.lost);
        assert!(world.signalled().is_empty(), "{:?}", world.signalled());
        assert_eq!(rounds.left, [A]);
    }

    /// The reap's lock decides what may still name the shell: before the
    /// reap a signal runs, after it none does, and while the lock is busy a
    /// read that must not wait runs nothing. Catches: a signal sent after
    /// the reap, when the pid may name a stranger.
    #[test]
    fn a_signal_runs_only_before_the_reap() {
        let reaping = Reaping::default();
        let before = reaping.while_unreaped(|| 1);
        let busy = {
            let _reaping = reaping.reap_lock();
            reaping.try_while_unreaped(|| 2)
        };
        let free = reaping.try_while_unreaped(|| 3);
        reaping.reap(|| Some(()));
        let after = (
            reaping.while_unreaped(|| 4),
            reaping.try_while_unreaped(|| 5),
        );
        assert_eq!((before, busy, free), (Some(1), None, Some(3)));
        assert_eq!(after, (None, None));
    }

    /// The capture's reads of `world`, under `owner`, the reap lock, whose
    /// value is true once the shell is reaped.
    fn capture_in(world: &World, owner: &Mutex<bool>) -> Captured<Fake> {
        capture_with(
            SID,
            under_lock(owner, |reaped: &bool| !*reaped),
            &|| world.list(),
            &|pid: u32| world.pin(pid),
            &|pid: u32| world.session(pid),
        )
    }

    /// The shell is reaped, or its reap holds the lock, and the number now
    /// leads a stranger's session: nothing is listed or read, so no stranger
    /// becomes an original. Free and unreaped, the same world is read.
    /// Catches: a capture that scans the bare number once the shell may be
    /// reaped.
    #[test]
    fn a_capture_after_or_during_the_reap_reads_nothing() {
        let world = World::new(&[(STRANGER, 1, SID)], |_, _| {});
        assert_eq!(
            capture_in(&world, &Mutex::new(true)),
            Err("its shell was already reaped")
        );
        let owner = Mutex::new(false);
        let reaping = owner.lock().unwrap();
        assert_eq!(
            capture_in(&world, &owner),
            Err("the lock its shell's reap takes was busy")
        );
        drop(reaping);
        assert_eq!(world.lists.get(), 0);
        let reads = world.reads.borrow().clone();
        assert!(reads.is_empty(), "{reads:?}");
        // The control.
        assert_eq!(
            capture_in(&world, &owner),
            Ok((vec![(STRANGER, (STRANGER, 1))], Vec::new()))
        );
    }

    /// The reap lock is held across the whole scan, so a reap that comes
    /// during it waits until every pid is read. Catches: a lock taken for
    /// the check and let go before the scan, which frees the reap mid-scan.
    #[test]
    fn the_capture_holds_the_reap_lock_across_its_scan() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        let owner = Arc::new(Mutex::new(false));
        let free = Arc::new(AtomicUsize::new(0));
        let asked = Arc::new(AtomicUsize::new(0));
        let (lock, seen_free, seen) = (owner.clone(), free.clone(), asked.clone());
        let world = World::new(&[(A, 1, SID), (M, 1, SID)], move |_, _| {
            seen.fetch_add(1, Ordering::SeqCst);
            if lock.try_lock().is_ok() {
                seen_free.fetch_add(1, Ordering::SeqCst);
            }
        });
        let got = capture_in(&world, &owner);
        assert_eq!(got, Ok((vec![original(A), original(M)], Vec::new())));
        // One listing and one session read per pid.
        assert_eq!(asked.load(Ordering::SeqCst), 3);
        let free = free.load(Ordering::SeqCst);
        assert_eq!(free, 0, "the reap lock was free mid-scan");
    }

    /// An exit probe whose answer the test sets, so a world's script can
    /// change it in the middle of a scan.
    struct Set(std::rc::Rc<std::cell::RefCell<ProbeState>>);

    impl Probe for Set {
        fn poll(&self) -> ProbeState {
            self.0.borrow().clone()
        }
    }

    /// The capture's reads of `world`, kept only if `probe` finds no exit
    /// before and after them.
    fn capture_watched_in(world: &World, probe: &impl Probe) -> Captured<Fake> {
        capture_with(
            SID,
            between_polls(probe),
            &|| world.list(),
            &|pid: u32| world.pin(pid),
            &|pid: u32| world.session(pid),
        )
    }

    /// A world where, at the first listing, the probe's answer becomes
    /// `then`, the original leaves, and a stranger's session takes the
    /// number: what a freed and reused shell pid would look like.
    fn flipping_to(then: ProbeState) -> (World, Set) {
        let state = std::rc::Rc::new(std::cell::RefCell::new(ProbeState::Running));
        let flips = state.clone();
        let world = World::new(&[(A, 1, SID)], move |seen, procs| {
            if seen == Seen::List(1) {
                *flips.borrow_mut() = then.clone();
                procs.remove(&A);
                procs.insert(STRANGER, (1, SID));
            }
        });
        (world, Set(state))
    }

    /// The shell's exit is posted while its session is scanned, and the
    /// number now leads a stranger's session: the scan is thrown away, so the
    /// stranger is never an original, and rounds run on what was kept signal
    /// nothing. A watch that fails mid-scan does the same, with its own
    /// reason. Catches: a probe checked before the scan but not after it,
    /// which keeps what a freed number fed the scan, or a failed watch read
    /// as a running shell.
    #[test]
    fn a_capture_whose_shell_exits_during_its_scan_keeps_nothing() {
        for (then, why) in [
            (ProbeState::Exited, SHELL_EXITED),
            (ProbeState::Unknown("broken".into()), EXIT_UNKNOWN),
        ] {
            let (world, probe) = flipping_to(then);
            let got = capture_watched_in(&world, &probe);
            assert_eq!(got, Err(why));
            // The scan ran, and was dropped.
            assert_eq!(world.lists.get(), 1);
            let originals = got.map(|(members, _)| members).unwrap_or_default();
            let rounds = world.run(&originals);
            assert!(rounds.lost);
            assert!(world.signalled().is_empty(), "{:?}", world.signalled());
        }
    }

    /// A probe that already says exited, or cannot tell, lets nothing be
    /// listed; one that finds no exit on both sides keeps the scan. Catches:
    /// an exited or unknown probe read as leave to scan, or a running one
    /// that refuses the shell's own session.
    #[test]
    fn a_capture_under_a_probe_reads_only_while_it_finds_no_exit() {
        for (state, why) in [
            (ProbeState::Exited, SHELL_EXITED),
            (ProbeState::Unknown("broken".into()), EXIT_UNKNOWN),
        ] {
            let world = World::new(&[(STRANGER, 1, SID)], |_, _| {});
            let probe = Set(std::rc::Rc::new(std::cell::RefCell::new(state)));
            assert_eq!(capture_watched_in(&world, &probe), Err(why));
            assert_eq!(world.lists.get(), 0);
            assert!(world.reads.borrow().is_empty());
        }
        // The control.
        let world = World::new(&[(A, 1, SID)], |_, _| {});
        let probe = Set(std::rc::Rc::new(std::cell::RefCell::new(
            ProbeState::Running,
        )));
        assert_eq!(
            capture_watched_in(&world, &probe),
            Ok((vec![original(A)], Vec::new()))
        );
    }
}
