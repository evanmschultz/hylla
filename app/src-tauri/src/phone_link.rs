//! The phone link's settings.db row, as the cascade the remote server reads.
//!
//! The row is the only source. Only where the data directory lives comes from
//! the environment, because settings.db is inside it.

use camino::Utf8Path;
use hylla_config::{Cascade, Layer, PinnedLeaf};
pub use hylla_settings::VIEW_AND_TYPE;
use hylla_settings::{
    AddressOrder, AddressPreference, InvalidPhoneLink, PhoneLink, PhoneLinkRoutes, Route,
    RouteClaim, TailscaleLookup,
};

/// What is known about an offered address, which is what the panel names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AddressKind {
    /// Tailscale itself lists it for this machine, or the tailnet's route
    /// leaves from it and the default route does not.
    Tailscale,
    /// A private home or office network address.
    Lan,
    /// Shared space (100.64.0.0/10) that neither Tailscale nor the routing
    /// table claims: an ISP's carrier NAT uses the same range, so it is named
    /// by address alone.
    Other,
}

impl AddressKind {
    fn declared(self) -> AddressPreference {
        match self {
            Self::Tailscale => AddressPreference::Tailscale,
            Self::Lan => AddressPreference::Lan,
            Self::Other => AddressPreference::Other,
        }
    }
}

/// One address this machine holds, offered as a choice.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct AddressChoice {
    pub kind: AddressKind,
    pub ip: std::net::Ipv4Addr,
    /// Its kind is in the declared order, so turning Pairing on may take it
    /// unasked. The first such choice is the one taken.
    pub take: bool,
}

/// 100.64.0.0/10: Tailscale's addresses and an ISP's carrier NAT alike.
fn shared_space(ip: std::net::Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    a == 100 && (64..128).contains(&b)
}

/// Only an address a phone can be told to dial: never a wildcard, loopback,
/// or public address, so a choice can never open the link to the internet.
/// `tailnet` is what Tailscale lists for this machine, or what the declared
/// route claim reads from the routing table; the range alone never makes an
/// address Tailscale.
#[must_use]
pub fn address_kind(ip: std::net::Ipv4Addr, tailnet: &[std::net::Ipv4Addr]) -> Option<AddressKind> {
    if !shared_space(ip) && !ip.is_private() {
        None
    } else if tailnet.contains(&ip) {
        Some(AddressKind::Tailscale)
    } else if ip.is_private() {
        Some(AddressKind::Lan)
    } else {
        Some(AddressKind::Other)
    }
}

/// This machine's tailnet addresses as Tailscale itself reports them. Empty
/// when Tailscale is absent, stopped, or too slow to answer.
#[cfg(not(unix))]
fn tailnet_ips(lookup: &TailscaleLookup) -> Vec<std::net::Ipv4Addr> {
    lookup
        .clis
        .iter()
        .find_map(|cli| tailscale_ip4(cli, lookup))
        .unwrap_or_default()
}

/// This machine's tailnet addresses as Tailscale itself reports them. Empty
/// when Tailscale is absent, stopped, or too slow to answer. A caller that
/// comes while the same lookup runs shares its answer and starts no child.
#[cfg(unix)]
fn tailnet_ips(lookup: &TailscaleLookup) -> Vec<std::net::Ipv4Addr> {
    with_lookups(|lookups| {
        shared_look(lookups, lookup, |reserved, cli| {
            tailscale_ip4(reserved, cli, lookup)
        })
    })
}

/// Runs the CLI (`$@`) beside a watcher that blocks reading stdin, a pipe
/// whose only write end this process holds. The kernel closes that end when
/// this process ends in any way, quit, crash or SIGKILL, so the watcher reads
/// EOF and kills the whole process group, where no code of ours could run.
/// The CLI gets fd 3 closed and a null stdin, so it holds no end of the pipe.
#[cfg(unix)]
const LOOKUP_SUPERVISOR: &str =
    "exec 3<&0; (read -r _ <&3; kill -s KILL 0) >/dev/null 2>&1 & exec \"$@\" 3<&- </dev/null";

/// How long the phone link polls for a lookup child it has told to end. It
/// bounds the polling: each sleep is cut to the time left.
#[cfg(unix)]
const LOOKUP_CLEANUP_GRACE: std::time::Duration = std::time::Duration::from_secs(2);

/// A lookup child as the phone link drives it. A test records the calls.
#[cfg(unix)]
trait LookupChild {
    /// The child's exit, if it has ended, without blocking.
    fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>>;
    /// KILL to the child's own process group, by its number.
    fn kill_group(&mut self) -> std::io::Result<()>;
    /// KILL to the child itself, through its handle.
    fn kill(&mut self) -> std::io::Result<()>;
    /// The child's process number, for a log line only.
    fn id(&self) -> u32;
}

/// The lookup child this process started and has not yet seen to exit.
#[cfg(unix)]
struct OwnedLookup(std::process::Child);

#[cfg(unix)]
impl LookupChild for OwnedLookup {
    fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        self.0.try_wait()
    }

    fn kill_group(&mut self) -> std::io::Result<()> {
        let Some(group) = group_operand(self.0.id()) else {
            return Err(std::io::Error::other(
                "the child's number names no group of its own",
            ));
        };
        // SAFETY: kill(2) takes plain integers and touches no memory.
        if unsafe { libc::kill(-group, libc::SIGKILL) } == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    fn kill(&mut self) -> std::io::Result<()> {
        self.0.kill()
    }

    fn id(&self) -> u32 {
        self.0.id()
    }
}

/// `id` as the number `kill` negates to name a group: only 2 and above, and
/// only what fits. Zero names the caller's own group, one names every process
/// the user may signal, and a number that wraps names another target.
#[cfg(unix)]
fn group_operand(id: u32) -> Option<libc::pid_t> {
    libc::pid_t::try_from(id).ok().filter(|group| *group >= 2)
}

/// How a lookup child ended, as far as this process saw.
#[cfg(unix)]
enum Settled {
    /// It exited by itself before the lookup's deadline.
    Exited(std::process::ExitStatus),
    /// It was told to end at the deadline and was then seen to exit.
    EndedByCleanup,
    /// The system says it is no child of this process any more: something
    /// else reaped it. Its number may name another process now, so it is
    /// never signalled, and its handle is not kept.
    Gone,
    /// It was not seen to exit. Its handle is kept, and it is never signalled
    /// again.
    Unresolved,
}

/// Whether a failed wait says the child is no child of this process any more.
#[cfg(unix)]
fn reaped(e: &std::io::Error) -> bool {
    e.raw_os_error() == Some(libc::ECHILD)
}

/// Waits for `child` until `wait` has passed, then tells it to end. Each
/// sleep is cut to the time left.
///
/// A failed wait says nothing about whether the child is still this
/// process's, so that arm sends no signal and waits no more; the pipe this
/// process holds closes when the lookup returns, and the watcher in the
/// child's group acts on that by itself. A later look tries the wait again.
#[cfg(unix)]
fn settle_lookup(
    child: &mut impl LookupChild,
    wait: std::time::Duration,
    poll: std::time::Duration,
    grace: std::time::Duration,
) -> Settled {
    let deadline = std::time::Instant::now() + wait;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Settled::Exited(status),
            Ok(None) => {
                let left = deadline.saturating_duration_since(std::time::Instant::now());
                if left.is_zero() {
                    return stop_at_deadline(child, poll, grace);
                }
                std::thread::sleep(poll.min(left));
            }
            Err(e) if reaped(&e) => {
                log::warn!(
                    "phone link: the Tailscale lookup's child {} was reaped outside this lookup \
                     ({e}); this process sent it no signal and keeps no hold on it",
                    child.id()
                );
                return Settled::Gone;
            }
            Err(e) => {
                log::error!(
                    "phone link: the Tailscale lookup's child {} cannot be waited on ({e}); its \
                     state is unknown, so this process sent it no signal",
                    child.id()
                );
                return Settled::Unresolved;
            }
        }
    }
}

/// Tells a child still running at the deadline to end, once, then polls for
/// its exit until `grace` has passed. No signal follows the first poll.
///
/// The signals rest on a premise this function does not establish: that
/// nothing else in this process reaps the child, so its number still names
/// it and its group. Card
/// unsafe-product-code-signals-a-group-or-pid-it-no-longer-holds-2026-11-15
/// holds that question.
#[cfg(unix)]
fn stop_at_deadline(
    child: &mut impl LookupChild,
    poll: std::time::Duration,
    grace: std::time::Duration,
) -> Settled {
    // The group first: it holds the real CLI that a wrapper script runs (see
    // where `tailscale_ip4` gives the child a group of its own).
    let group = said(&child.kill_group());
    let leader = said(&child.kill());
    let until = std::time::Instant::now() + grace;
    let polled = loop {
        match child.try_wait() {
            Ok(Some(_)) => break Ok(true),
            Ok(None) => {
                let left = until.saturating_duration_since(std::time::Instant::now());
                if left.is_zero() {
                    break Ok(false);
                }
                std::thread::sleep(poll.min(left));
            }
            Err(e) => break Err(e),
        }
    };
    let id = child.id();
    match polled {
        Ok(true) => {
            log::warn!(
                "phone link: the Tailscale lookup's child {id} was ended at its deadline \
                 (group KILL: {group}; KILL: {leader})"
            );
            Settled::EndedByCleanup
        }
        Ok(false) => {
            log::error!(
                "phone link: UNRESOLVED: the Tailscale lookup's child {id} was not seen to exit \
                 within {grace:?} of its deadline (group KILL: {group}; KILL: {leader})"
            );
            Settled::Unresolved
        }
        Err(e) if reaped(&e) => {
            log::warn!(
                "phone link: the Tailscale lookup's child {id} was reaped outside this lookup \
                 after its deadline ({e}); no signal follows (group KILL: {group}; KILL: \
                 {leader})"
            );
            Settled::Gone
        }
        Err(e) => {
            log::error!(
                "phone link: UNRESOLVED: the Tailscale lookup's child {id} cannot be waited on \
                 after its deadline ({e}); its state is unknown (group KILL: {group}; KILL: \
                 {leader})"
            );
            Settled::Unresolved
        }
    }
}

/// A signal's result, for a log line.
#[cfg(unix)]
fn said(sent: &std::io::Result<()>) -> String {
    match sent {
        Ok(()) => "sent".to_owned(),
        Err(e) => format!("failed: {e}"),
    }
}

/// Locks `m`, taking it over from a holder that panicked: every state here
/// is whole between statements.
#[cfg(unix)]
fn locked<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The phone link's lookups. One look runs at a time and takes the slot
/// before it starts a child, so two looks never both start one; a caller
/// that comes meanwhile waits for it. A child not seen to exit stays here:
/// at most one owned lookup leader per app process. What that leader
/// started is not counted here.
#[cfg(unix)]
struct Lookups<C> {
    state: std::sync::Mutex<LookupState<C>>,
    /// Told when a look ends, so a caller waiting on it wakes.
    ended: std::sync::Condvar,
}

#[cfg(unix)]
struct LookupState<C> {
    slot: LookupSlot<C>,
    /// How many looks have started: each look's number.
    started: u64,
    /// The newest ended look: its number, what it looked up, and its answer.
    last: Option<(u64, TailscaleLookup, Vec<std::net::Ipv4Addr>)>,
    /// How many callers wait for the running look now.
    waiting: usize,
}

#[cfg(unix)]
enum LookupSlot<C> {
    /// No look runs and no child is unresolved.
    Free,
    /// A look holds the slot. `until` is when it must have ended, if that
    /// time can be named.
    Running {
        look: u64,
        lookup: TailscaleLookup,
        until: Option<std::time::Instant>,
    },
    /// A look ended without seeing this child exit. `failing` is set while
    /// its wait fails, so that failure is logged once.
    Unresolved { child: C, failing: bool },
}

#[cfg(unix)]
impl<C> Lookups<C> {
    const fn new() -> Self {
        Self {
            state: std::sync::Mutex::new(LookupState {
                slot: LookupSlot::Free,
                started: 0,
                last: None,
                waiting: 0,
            }),
            ended: std::sync::Condvar::new(),
        }
    }
}

#[cfg(all(unix, not(test)))]
static LOOKUPS: Lookups<OwnedLookup> = Lookups::new();

/// The app's one set of lookups.
#[cfg(all(unix, not(test)))]
fn with_lookups<R>(f: impl FnOnce(&Lookups<OwnedLookup>) -> R) -> R {
    f(&LOOKUPS)
}

/// One set of lookups per test thread: the tests run many looks at once in
/// one process, each with a fake CLI of its own and some timed, so a shared
/// slot would make them wait on each other. The sharing itself is tested on
/// a set of its own.
#[cfg(all(unix, test))]
fn with_lookups<R>(f: impl FnOnce(&Lookups<OwnedLookup>) -> R) -> R {
    thread_local! {
        static OWN: Lookups<OwnedLookup> = const { Lookups::new() };
    }
    OWN.with(f)
}

/// The longest a look of `lookup` runs: each CLI's wait and clean-up grace,
/// and one grace more for starting and reading. `None` when that is past
/// what a clock can name.
#[cfg(unix)]
fn look_until(lookup: &TailscaleLookup) -> Option<std::time::Instant> {
    let per_cli =
        std::time::Duration::from_millis(lookup.wait_ms.get()).saturating_add(LOOKUP_CLEANUP_GRACE);
    let clis = u32::try_from(lookup.clis.len()).unwrap_or(u32::MAX);
    std::time::Instant::now().checked_add(
        per_cli
            .saturating_mul(clis)
            .saturating_add(LOOKUP_CLEANUP_GRACE),
    )
}

/// What a caller of a look gets.
#[cfg(unix)]
enum Turn<'a, C: LookupChild> {
    /// The slot: this caller runs the look.
    Run(Reserved<'a, C>),
    /// The answer of the same look, which ran while this caller waited.
    Shared(Vec<std::net::Ipv4Addr>),
    /// No look may run now, and why.
    Refused(String),
}

#[cfg(unix)]
impl<C: LookupChild> Lookups<C> {
    /// The slot for a look of `lookup`, the answer of the same look that runs
    /// now, or why neither.
    ///
    /// While a look runs, this waits for it to end, at most until its bound.
    /// A look of the same `lookup` gives its answer; after any other, this
    /// takes the slot. An unresolved child is polled once, without blocking
    /// and without a signal: its exit seen here, or the system saying it is
    /// no child of this process any more, frees the slot. A poll that fails
    /// otherwise leaves it closed, and the next call polls again.
    fn reserve(&self, lookup: &TailscaleLookup) -> Turn<'_, C> {
        let mut state = locked(&self.state);
        loop {
            match &mut state.slot {
                LookupSlot::Free => break,
                LookupSlot::Unresolved { child, failing } => match child.try_wait() {
                    Ok(Some(_)) => {
                        log::info!(
                            "phone link: the Tailscale lookup's kept child {} was seen to exit; \
                             lookups start again",
                            child.id()
                        );
                        break;
                    }
                    Err(e) if reaped(&e) => {
                        log::warn!(
                            "phone link: the Tailscale lookup's kept child {} was reaped outside \
                             this lookup ({e}); it was sent no signal, and lookups start again",
                            child.id()
                        );
                        break;
                    }
                    Ok(None) => {
                        if std::mem::take(failing) {
                            log::info!(
                                "phone link: the Tailscale lookup's kept child {} can be waited \
                                 on again, and still runs",
                                child.id()
                            );
                        }
                        return Turn::Refused(format!(
                            "an earlier lookup's child {} has still not been seen to exit",
                            child.id()
                        ));
                    }
                    Err(e) => {
                        if !std::mem::replace(failing, true) {
                            log::error!(
                                "phone link: the Tailscale lookup's kept child {} cannot be \
                                 waited on ({e}); it is never signalled, no lookup starts while \
                                 it is kept, and each later look tries the wait again",
                                child.id()
                            );
                        }
                        return Turn::Refused(format!(
                            "an earlier lookup's child {} cannot be waited on ({e})",
                            child.id()
                        ));
                    }
                },
                LookupSlot::Running {
                    look,
                    lookup: theirs,
                    until,
                } => {
                    let (look, until, shares) = (*look, *until, *theirs == *lookup);
                    let left = until
                        .map(|until| until.saturating_duration_since(std::time::Instant::now()));
                    if left.is_some_and(|left| left.is_zero()) {
                        log::warn!(
                            "phone link: the running Tailscale lookup passed its bound; this \
                             look has no Tailscale list"
                        );
                        return Turn::Refused("the running lookup passed its bound".to_owned());
                    }
                    state.waiting += 1;
                    state = match left {
                        Some(left) => {
                            self.ended
                                .wait_timeout(state, left)
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .0
                        }
                        None => self
                            .ended
                            .wait(state)
                            .unwrap_or_else(std::sync::PoisonError::into_inner),
                    };
                    state.waiting -= 1;
                    if let Some((ended, theirs, answer)) = &state.last {
                        if shares && *ended >= look && *theirs == *lookup {
                            return Turn::Shared(answer.clone());
                        }
                    }
                }
            }
        }
        state.started += 1;
        state.slot = LookupSlot::Running {
            look: state.started,
            lookup: lookup.clone(),
            until: look_until(lookup),
        };
        Turn::Run(Reserved {
            lookups: self,
            child: None,
            answer: None,
        })
    }
}

/// The slot, held by one look. Dropping it gives the slot back, on an unwind
/// too: free when no child is held, else holding the child. It also gives
/// the look's answer, empty if none was set, to every caller waiting on it.
#[cfg(unix)]
struct Reserved<'a, C: LookupChild> {
    lookups: &'a Lookups<C>,
    child: Option<C>,
    answer: Option<Vec<std::net::Ipv4Addr>>,
}

#[cfg(unix)]
impl<C: LookupChild> Reserved<'_, C> {
    /// Takes the started child, and lends it back to be driven.
    fn hold(&mut self, child: C) -> &mut C {
        self.child.insert(child)
    }

    /// The child, once it was seen to exit or is no child of this process
    /// any more; no child is held after this.
    fn seen_to_exit(&mut self) -> Option<C> {
        self.child.take()
    }

    /// Whether a child not seen to exit is held, which ends the look.
    fn keeps_child(&self) -> bool {
        self.child.is_some()
    }

    /// The look's answer, given to the callers waiting on it.
    fn answered(&mut self, answer: Vec<std::net::Ipv4Addr>) {
        self.answer = Some(answer);
    }
}

#[cfg(unix)]
impl<C: LookupChild> Drop for Reserved<'_, C> {
    fn drop(&mut self) {
        let mut state = locked(&self.lookups.state);
        let next = match self.child.take() {
            Some(child) => {
                log::error!(
                    "phone link: the Tailscale lookup's child {} is kept unresolved; no new \
                     lookup starts until it is seen to exit",
                    child.id()
                );
                LookupSlot::Unresolved {
                    child,
                    failing: false,
                }
            }
            None => LookupSlot::Free,
        };
        if let LookupSlot::Running { look, lookup, .. } = std::mem::replace(&mut state.slot, next) {
            if state.waiting > 0 {
                log::debug!(
                    "phone link: {} callers share this Tailscale lookup's answer",
                    state.waiting
                );
            }
            state.last = Some((look, lookup, self.answer.take().unwrap_or_default()));
        }
        drop(state);
        self.lookups.ended.notify_all();
    }
}

/// One look of `lookup` on `lookups`: each CLI in turn through `ask`, until
/// one answers, or a child is kept unresolved, which ends the look. A caller
/// that comes while the same look runs gets its answer and runs nothing.
/// Whether a look may run is decided once, for every CLI.
#[cfg(unix)]
fn shared_look<C: LookupChild>(
    lookups: &Lookups<C>,
    lookup: &TailscaleLookup,
    mut ask: impl FnMut(&mut Reserved<'_, C>, &str) -> Option<Vec<std::net::Ipv4Addr>>,
) -> Vec<std::net::Ipv4Addr> {
    let mut reserved = match lookups.reserve(lookup) {
        Turn::Run(reserved) => reserved,
        Turn::Shared(answer) => return answer,
        Turn::Refused(why) => {
            log::debug!("phone link: no Tailscale lookup was started: {why}");
            return Vec::new();
        }
    };
    let mut found = Vec::new();
    for cli in &lookup.clis {
        if let Some(answer) = ask(&mut reserved, cli) {
            found = answer;
            break;
        }
        if reserved.keeps_child() {
            break;
        }
    }
    reserved.answered(found.clone());
    found
}

/// The most bytes of a lookup's answer that are used. `tailscale ip -4`
/// prints a few short lines.
#[cfg(unix)]
const LOOKUP_ANSWER_CAP: usize = 64 * 1024;

/// How many interrupted reads one drain tries again, over the whole drain.
#[cfg(unix)]
const LOOKUP_DRAIN_RETRIES: u32 = 8;

/// The read end of a lookup child's output as the drain uses it. A test
/// scripts the answers.
#[cfg(unix)]
trait AnswerPipe {
    /// Makes a read of the empty pipe return at once, keeping every other
    /// status flag.
    fn set_nonblocking(&mut self) -> std::io::Result<()>;
    /// One `read(2)` into `buf`, with the system's own error number on failure.
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize>;
}

/// A read end this process owns and shares with no other reader of its own.
#[cfg(unix)]
struct OwnedAnswer<R>(R);

#[cfg(unix)]
impl<R: std::os::fd::AsRawFd> AnswerPipe for OwnedAnswer<R> {
    fn set_nonblocking(&mut self) -> std::io::Result<()> {
        let fd = self.0.as_raw_fd();
        // POSIX, fcntl: "Applications using these functions should do a
        // read-modify-write operation on them", so the flags read are kept.
        // SAFETY: fcntl(F_GETFL) takes a descriptor this value owns and no pointer.
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if flags == -1 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: fcntl(F_SETFL) takes the same descriptor and a plain integer.
        if unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } == -1 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }

    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        // SAFETY: `buf` is a live, writable slice of `buf.len()` bytes.
        let n = unsafe { libc::read(self.0.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
        usize::try_from(n).map_err(|_| std::io::Error::last_os_error())
    }
}

/// The bytes `pipe` gives before its end, before it would block, or before
/// the cap: never a wait for a writer.
///
/// The read end is made non-blocking first, so an empty pipe a writer still
/// holds answers at once. POSIX, read, on an empty pipe: "If some process has
/// the pipe open for writing and O_NONBLOCK is set, read() shall return -1
/// and set errno to \[EAGAIN\]", and "If no process has the pipe open for
/// writing, read() shall return 0 to indicate end-of-file." Every turn of the
/// loop takes at least one byte of a fixed budget, spends one of a fixed
/// count of retries, or returns.
///
/// What it does not do: wait for an answer a process writes after the drain
/// (a wrapper that exits before its child answers gives a short or empty
/// answer), or free a child that filled the pipe before it exited (that one
/// stays blocked until the lookup's deadline).
///
/// # Errors
/// Why nothing may be used: the flag could not be set, a read failed, more
/// interrupted reads than the retries, or more bytes than the cap. No part
/// of the bytes is returned then.
#[cfg(unix)]
fn drain_answer(pipe: &mut impl AnswerPipe) -> Result<Vec<u8>, String> {
    pipe.set_nonblocking()
        .map_err(|e| format!("its output could not be made non-blocking ({e})"))?;
    // One byte past the cap tells an answer of exactly the cap from a longer one.
    let mut buf = vec![0u8; LOOKUP_ANSWER_CAP + 1];
    let mut taken = 0;
    let mut retries = LOOKUP_DRAIN_RETRIES;
    while taken < buf.len() {
        match pipe.read(&mut buf[taken..]) {
            Ok(0) => {
                buf.truncate(taken);
                return Ok(buf);
            }
            Ok(n) => taken = taken.saturating_add(n).min(buf.len()),
            Err(e) => match e.raw_os_error() {
                Some(code) if code == libc::EAGAIN || code == libc::EWOULDBLOCK => {
                    buf.truncate(taken);
                    return Ok(buf);
                }
                Some(libc::EINTR) if retries > 0 => retries -= 1,
                Some(libc::EINTR) => {
                    return Err(format!(
                        "its output was interrupted more than {LOOKUP_DRAIN_RETRIES} times"
                    ))
                }
                _ => return Err(format!("its output could not be read ({e})")),
            },
        }
    }
    Err(format!("it wrote more than {LOOKUP_ANSWER_CAP} bytes"))
}

/// The addresses in a lookup's answer, one a line; any other line is dropped.
#[cfg(unix)]
fn answer_addresses(out: &str) -> Vec<std::net::Ipv4Addr> {
    out.lines().filter_map(|l| l.trim().parse().ok()).collect()
}

/// Without the one-slot rule and the bounded drain, which are built for Unix
/// only: this lookup waits, ends its child through its handle, and reads to
/// the end of the pipe, with no bound on that read. Card
/// unsafe-product-code-signals-a-group-or-pid-it-no-longer-holds-2026-11-15
/// holds the scope.
#[cfg(not(unix))]
fn tailscale_ip4(cli: &str, lookup: &TailscaleLookup) -> Option<Vec<std::net::Ipv4Addr>> {
    use std::io::Read as _;
    let (mut command, owner_alive) = {
        let mut command = std::process::Command::new(cli);
        command.stdin(std::process::Stdio::null());
        (command, ())
    };
    command
        .args(["ip", "-4"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    let mut child = command.spawn().ok()?;
    drop(command);
    let deadline =
        std::time::Instant::now() + std::time::Duration::from_millis(lookup.wait_ms.get());
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(lookup.poll_ms.get()));
            }
            Ok(None) | Err(_) => {
                // Best effort: a child that will not die is reaped by the OS
                // when this process exits; the lookup has already given up.
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    drop(owner_alive);
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    status
        .success()
        .then(|| out.lines().filter_map(|l| l.trim().parse().ok()).collect())
}

#[cfg(unix)]
fn tailscale_ip4(
    reserved: &mut Reserved<'_, OwnedLookup>,
    cli: &str,
    lookup: &TailscaleLookup,
) -> Option<Vec<std::net::Ipv4Addr>> {
    let (mut command, owner_alive) = {
        // std's pipe is close-on-exec, so no other child this app spawns can
        // hold the write end open past this process.
        let (reader, writer) = match std::io::pipe() {
            Ok(pipe) => pipe,
            Err(e) => {
                log::error!(
                    "phone link: no Tailscale lookup was started: its watcher's pipe could not \
                     be made ({e})"
                );
                return None;
            }
        };
        let mut command = std::process::Command::new("/bin/sh");
        command
            .args(["-c", LOOKUP_SUPERVISOR, "sh", cli])
            .stdin(reader);
        // Its own process group, so giving up ends the whole CLI: Tailscale's
        // shipped wrapper script runs the real binary without `exec`, and a
        // KILL to the script alone would leave that binary running.
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        (command, writer)
    };
    command
        .args(["ip", "-4"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    let child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            log::error!("phone link: the Tailscale lookup of {cli} could not be started ({e})");
            return None;
        }
    };
    // Drops this process's copy of the read end; only the watcher reads.
    drop(command);
    let settled = settle_lookup(
        reserved.hold(OwnedLookup(child)),
        std::time::Duration::from_millis(lookup.wait_ms.get()),
        std::time::Duration::from_millis(lookup.poll_ms.get()),
        LOOKUP_CLEANUP_GRACE,
    );
    let status = match settled {
        Settled::Exited(status) => status,
        Settled::EndedByCleanup | Settled::Gone => {
            drop(reserved.seen_to_exit());
            return None;
        }
        // The child stays with `reserved`, which puts it in the slot.
        Settled::Unresolved => return None,
    };
    let mut child = reserved.seen_to_exit()?.0;
    // The CLI has exited; closing the pipe lets the watcher end itself and
    // anything the CLI left running in its group.
    drop(owner_alive);
    // Taken once, into this local: no other reader in this process holds it.
    let Some(stdout) = child.stdout.take() else {
        log::error!("phone link: the Tailscale lookup's child had no output pipe");
        return None;
    };
    let mut answer = OwnedAnswer(stdout);
    let out = match drain_answer(&mut answer)
        .and_then(|bytes| String::from_utf8(bytes).map_err(|e| format!("it is not UTF-8 ({e})")))
    {
        Ok(out) => out,
        Err(why) => {
            log::error!(
                "phone link: the Tailscale lookup's answer was not used: {why}; this look has \
                 no Tailscale list"
            );
            return None;
        }
    };
    status.success().then(|| answer_addresses(&out))
}

/// A route probe cannot see secondary interfaces. Ask the OS without opening a port.
#[cfg(unix)]
pub fn interface_holds(ip: std::net::Ipv4Addr) -> Option<bool> {
    let mut first = std::ptr::null_mut();
    // SAFETY: getifaddrs initializes the pointer on success. Its list and socket
    // addresses stay valid until the matching freeifaddrs below.
    unsafe {
        if libc::getifaddrs(&mut first) != 0 || first.is_null() {
            return None;
        }
        let mut node = first;
        let mut held = false;
        while !node.is_null() {
            let addr = (*node).ifa_addr;
            if !addr.is_null() && i32::from((*addr).sa_family) == libc::AF_INET {
                let inet = &*addr.cast::<libc::sockaddr_in>();
                if inet.sin_addr.s_addr.to_ne_bytes() == ip.octets() {
                    held = true;
                    break;
                }
            }
            node = (*node).ifa_next;
        }
        libc::freeifaddrs(first);
        Some(held)
    }
}

/// Without an interface inventory the desktop cannot assert address loss.
#[cfg(not(unix))]
pub fn interface_holds(_: std::net::Ipv4Addr) -> Option<bool> {
    None
}

/// The source address the OS would use to reach `probe`. A UDP connect only
/// consults the routing table; no packet leaves the machine.
fn route_source(probe: std::net::SocketAddrV4) -> Option<std::net::Ipv4Addr> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect(probe).ok()?;
    match socket.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(ip) => Some(ip),
        std::net::IpAddr::V6(_) => None,
    }
}

/// Where this machine's traffic to each declared probe leaves from now, in the probes' order:
/// the cheap look the desktop takes every network check. One routing-table read per probe and no
/// packet sent, so it costs nothing to repeat; it changes when a network is gained or lost
/// (Wi-Fi joined or left, Tailscale up or down), and only then is the full lookup run again.
///
/// # Errors
/// The shipped Tailscale lookup, which names the probes, does not parse.
pub fn route_mark() -> Result<Vec<Option<std::net::Ipv4Addr>>, hylla_settings::SettingsError> {
    let lookup = hylla_settings::shipped_tailscale_lookup()?;
    Ok(lookup
        .route_probes
        .iter()
        .copied()
        .map(route_source)
        .collect())
}

/// This machine's offerable addresses in the declared order. Empty when no
/// network is up.
///
/// # Errors
/// The shipped Tailscale lookup does not parse.
pub fn address_choices(
    order: &AddressOrder,
) -> Result<Vec<AddressChoice>, hylla_settings::SettingsError> {
    let lookup = hylla_settings::shipped_tailscale_lookup()?;
    Ok(address_choices_with(&lookup, order))
}

fn address_choices_with(lookup: &TailscaleLookup, order: &AddressOrder) -> Vec<AddressChoice> {
    let sources: Vec<_> = lookup
        .route_probes
        .iter()
        .map(|&probe| (probe, route_source(probe)))
        .collect();
    choices_seen(
        tailnet_ips(lookup),
        &sources,
        lookup.route_claim.as_ref(),
        order,
    )
}

/// `listed` is Tailscale's own list; `sources` is each route probe and the
/// address its route leaves from.
fn choices_seen(
    listed: Vec<std::net::Ipv4Addr>,
    sources: &[(std::net::SocketAddrV4, Option<std::net::Ipv4Addr>)],
    claim: Option<&RouteClaim>,
    order: &AddressOrder,
) -> Vec<AddressChoice> {
    let mut tailnet = listed;
    if let Some(ip) = claim.and_then(|claim| route_claimed(claim, sources)) {
        if !tailnet.contains(&ip) {
            tailnet.push(ip);
        }
    }
    let routed = sources.iter().filter_map(|(_, source)| *source);
    choices_from(tailnet.iter().copied().chain(routed), &tailnet, order)
}

/// Tailscale's address as the routing table shows it: the tailnet probe leaves
/// from shared space, and from an address the default route does not use.
/// Carrier NAT gives both probes the same source, so it claims nothing.
fn route_claimed(
    claim: &RouteClaim,
    sources: &[(std::net::SocketAddrV4, Option<std::net::Ipv4Addr>)],
) -> Option<std::net::Ipv4Addr> {
    let source = |probe| {
        sources
            .iter()
            .find(|(p, _)| *p == probe)
            .and_then(|(_, source)| *source)
    };
    let tailnet = source(claim.tailnet_probe)?;
    (shared_space(tailnet) && Some(tailnet) != source(claim.default_probe)).then_some(tailnet)
}

/// Classified, deduplicated, and sorted by the declared order; kinds it
/// leaves out come last and are never taken unasked.
fn choices_from(
    found: impl IntoIterator<Item = std::net::Ipv4Addr>,
    tailnet: &[std::net::Ipv4Addr],
    order: &AddressOrder,
) -> Vec<AddressChoice> {
    let rank = |kind: AddressKind| order.iter().position(|p| *p == kind.declared());
    let mut choices: Vec<AddressChoice> = Vec::new();
    for ip in found {
        let Some(kind) = address_kind(ip, tailnet) else {
            continue;
        };
        if !choices.iter().any(|c| c.ip == ip) {
            choices.push(AddressChoice {
                kind,
                ip,
                take: rank(kind).is_some(),
            });
        }
    }
    choices.sort_by_key(|c| rank(c.kind).unwrap_or(order.len()));
    choices
}

/// The route a kind of address is, if a phone may be offered it as one. Shared space Tailscale
/// does not claim is no route: an ISP's carrier NAT uses the same range.
#[must_use]
pub fn route_of(kind: AddressKind) -> Option<Route> {
    match kind {
        AddressKind::Lan => Some(Route::Lan),
        AddressKind::Tailscale => Some(Route::Tailscale),
        AddressKind::Other => None,
    }
}

/// Every address the link may listen on, at `listen`'s port, with the route each is: `listen`
/// first, then this machine's other addresses on a route. The LAN is the network the default
/// route leaves by and the tailnet only the owner's own devices; shared space Tailscale does not
/// claim is no route. When the stored address is gone, only a confirmed tailnet address
/// can replace it: a different Wi-Fi network is not the one the person chose. Loopback stays local.
#[must_use]
pub fn candidates(
    listen: std::net::SocketAddr,
    choices: &[AddressChoice],
) -> Vec<(std::net::SocketAddr, Option<Route>)> {
    let own = choices
        .iter()
        .find(|c| std::net::IpAddr::V4(c.ip) == listen.ip());
    std::iter::once((listen, own.and_then(|c| route_of(c.kind))))
        .chain(choices.iter().filter_map(|c| {
            let route = route_of(c.kind)?;
            let addr = std::net::SocketAddr::from((c.ip, listen.port()));
            let allowed =
                own.is_some() || (!listen.ip().is_loopback() && route == Route::Tailscale);
            (addr != listen && allowed).then_some((addr, Some(route)))
        }))
        .collect()
}

/// The addresses to listen on now: each candidate on a route in `wanted` — the routes a paired
/// device uses, and the next pairing's while its code is on screen — and nothing else. An
/// address on no route is never opened to a network; loopback, which nothing off this machine
/// reaches, is listened on while `in_use` (a device is paired, or a code is on screen).
#[must_use]
pub fn listen_set(
    candidates: &[(std::net::SocketAddr, Option<Route>)],
    wanted: &[Route],
    in_use: bool,
) -> Vec<std::net::SocketAddr> {
    candidates
        .iter()
        .filter(|(addr, route)| match route {
            Some(route) => wanted.contains(route),
            None => in_use && addr.ip().is_loopback(),
        })
        .map(|(addr, _)| *addr)
        .collect()
}

/// Why a device is refused on the listener it reached. Logged on the desktop only: the phone is
/// told the uniform refusal, so a stranger learns nothing from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OffRoute {
    /// The device did not choose this network; `None` is a phone pairing, held to the networks
    /// the next pairing offers.
    NotChosen {
        device: Option<String>,
        route: Route,
        arrived: std::net::SocketAddr,
    },
    /// An address this desktop can place on no network a device may choose.
    Unrouted { arrived: std::net::SocketAddr },
    /// No device's choice can be read, so none is assumed.
    Unreadable { arrived: std::net::SocketAddr },
    /// A pairing while no window shows the code: a code works only while shown.
    CodeNotShown { arrived: std::net::SocketAddr },
}

impl std::fmt::Display for OffRoute {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = |route: &Route| match route {
            Route::Lan => "the home network",
            Route::Tailscale => "Tailscale",
        };
        match self {
            Self::NotChosen {
                device: Some(id),
                route,
                arrived,
            } => write!(
                f,
                "off route: device {id} reached {arrived} on {}, which it does not use",
                name(route)
            ),
            Self::NotChosen {
                device: None,
                route,
                arrived,
            } => write!(
                f,
                "off route: a pairing reached {arrived} on {}, which pairing does not offer",
                name(route)
            ),
            Self::Unrouted { arrived } => write!(
                f,
                "off route: {arrived} is on no network a device may choose"
            ),
            Self::Unreadable { arrived } => write!(
                f,
                "off route: a connection reached {arrived} while the networks devices use can't be read"
            ),
            Self::CodeNotShown { arrived } => write!(
                f,
                "a pairing reached {arrived} while no window shows the pairing code"
            ),
        }
    }
}

/// The served addresses a device with `routes` dials, in its order of preference: each route's
/// addresses in turn. An address served for no route this device has is left out.
#[must_use]
pub fn listing(
    served: &[(std::net::SocketAddr, Route)],
    routes: &[Route],
) -> Vec<std::net::SocketAddr> {
    routes
        .iter()
        .flat_map(|route| {
            served
                .iter()
                .filter(move |(_, r)| r == route)
                .map(|(addr, _)| *addr)
        })
        .collect()
}

/// Each address the link may serve on and the route it is, and each device's routes: what tells
/// a phone where to dial, and what every connection is checked against. Written by the host
/// whenever either changes.
#[derive(Default)]
pub struct RouteBook(std::sync::RwLock<Book>);

#[derive(Default, Clone)]
struct Book {
    served: Vec<(std::net::SocketAddr, Route)>,
    routes: Option<PhoneLinkRoutes>,
    /// Some window shows the pairing code now.
    code_shown: bool,
}

impl RouteBook {
    /// Whether `device` (`None`: a phone pairing now) may use the listener at `arrived`: the
    /// network it is must be one the device chose, or, for a pairing, one the next pairing
    /// offers, and only while some window shows the code. Loopback is no network: nothing off
    /// this machine reaches it, but a pairing there still needs the code on screen.
    ///
    /// # Errors
    /// The [`OffRoute`] reason, for the desktop's log.
    pub fn admits(
        &self,
        arrived: std::net::SocketAddr,
        device: Option<&str>,
    ) -> Result<(), OffRoute> {
        let book = self
            .0
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if device.is_none() && !book.code_shown {
            return Err(OffRoute::CodeNotShown { arrived });
        }
        let Some(route) = book
            .served
            .iter()
            .find(|(addr, _)| *addr == arrived)
            .map(|(_, route)| *route)
        else {
            return if arrived.ip().is_loopback() {
                Ok(())
            } else {
                Err(OffRoute::Unrouted { arrived })
            };
        };
        let Some(routes) = &book.routes else {
            return Err(OffRoute::Unreadable { arrived });
        };
        let chosen = device.map_or(routes.next.as_slice(), |id| routes.of(id));
        if chosen.contains(&route) {
            Ok(())
        } else {
            Err(OffRoute::NotChosen {
                device: device.map(str::to_owned),
                route,
                arrived,
            })
        }
    }

    pub fn set(&self, served: Vec<(std::net::SocketAddr, Route)>, routes: Option<PhoneLinkRoutes>) {
        let mut book = self
            .0
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        book.served = served;
        book.routes = routes;
    }

    /// Whether some window shows the pairing code now. Set the moment a window says so, before
    /// any listener follows, so a code taken off screen pairs nothing from then on.
    pub fn set_code_shown(&self, shown: bool) {
        self.0
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .code_shown = shown;
    }

    pub fn set_routes(&self, routes: Option<PhoneLinkRoutes>) {
        self.0
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .routes = routes;
    }

    /// The served addresses on `routes`, in their order.
    #[must_use]
    pub fn listing_for(&self, routes: &[Route]) -> Vec<std::net::SocketAddr> {
        listing(
            &self
                .0
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .served,
            routes,
        )
    }

    /// Where device `id` should dial, preferred first. Empty when nothing is served on any of
    /// its routes now, or no routes row is readable: the phone then keeps what it has.
    #[must_use]
    pub fn for_device(&self, id: &str) -> Vec<std::net::SocketAddr> {
        let book = self
            .0
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        book.routes
            .map(|routes| listing(&book.served, routes.of(id)))
            .unwrap_or_default()
    }
}

/// Declares `also` as the addresses served beside the bind; none declares nothing.
pub fn with_also_bind(cascade: &mut Cascade, also: &[std::net::SocketAddr]) {
    if also.is_empty() {
        return;
    }
    let listed: Vec<String> = also.iter().map(ToString::to_string).collect();
    cascade.push(row_layer(vec![(
        "ALSO_BIND",
        PinnedLeaf::Str(listed.join(",")),
    )]));
}

/// The declaration's cascade. `data_root` is the resolved data directory,
/// where the link keeps its key and paired phones.
///
/// # Errors
/// A row that would not pass [`PhoneLink::validate`]: settings.db can be
/// edited from outside the app, so the refusal is repeated at the point of use.
pub fn cascade(link: &PhoneLink, data_root: &Utf8Path) -> Result<Cascade, Vec<InvalidPhoneLink>> {
    link.validate()?;
    let t = &link.tuning;
    let joined = |items: &[u64]| {
        items
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(",")
    };
    let mut commands: Vec<&str> = VIEW_AND_TYPE.to_vec();
    for entry in &link.commands {
        if !commands.contains(&entry.as_str()) {
            commands.push(entry);
        }
    }
    let mut leaves: Vec<(&str, PinnedLeaf)> = vec![
        ("COMMANDS", PinnedLeaf::Str(commands.join(","))),
        ("OSC_SELECTORS", PinnedLeaf::Str(joined(&t.osc_selectors))),
        ("RECORD_BUCKETS", PinnedLeaf::Str(joined(&t.record_buckets))),
    ];
    if link.enabled {
        if let Some(listen) = &link.listen {
            leaves.push(("BIND", PinnedLeaf::Str(listen.trim().to_owned())));
        }
    }
    if !t.origins.is_empty() {
        leaves.push(("ORIGINS", PinnedLeaf::Str(t.origins.join(","))));
    }
    for (key, n) in [
        ("PAIRING_TTL_SECS", t.pairing_ttl_secs),
        ("DEVICE_TTL_SECS", t.device_ttl_secs),
        ("EXPIRY_RECHECK_SECS", t.expiry_recheck_secs),
        ("REPLAY_RING_BYTES", t.replay_ring_bytes),
        ("BROADCAST_CHUNKS", t.broadcast_chunks),
        ("OSC_MAX_BYTES", t.osc_max_bytes),
        ("REPLY_HOLD_MAX", t.reply_hold_max),
        ("TYPING_HOLD_MS", t.typing_hold_ms),
        ("TYPING_WAIT_LIMIT_MS", t.typing_wait_limit_ms),
        ("TYPING_QUEUE_MAX", t.typing_queue_max),
        ("REPAINT_HOLD_MS", t.repaint_hold_ms),
        ("REPAINT_WAIT_LIMIT_MS", t.repaint_wait_limit_ms),
        ("OUTBOUND_FRAMES", t.outbound_frames),
        ("CONCURRENT_CALLS", t.concurrent_calls),
        ("MAX_FRAME_BYTES", t.max_frame_bytes),
        ("REPLY_PART_BYTES", t.reply_part_bytes),
        ("HELD_REPLY_BYTES", t.held_reply_bytes),
        ("HELD_REPLY_IDLE_MS", t.held_reply_idle_ms),
        ("BOARD_START_WAIT_MS", t.board_start_wait_ms),
        ("PENDING_HANDSHAKES", t.pending_handshakes),
        ("HANDSHAKES_PER_SOURCE", t.handshakes_per_source),
        ("HANDSHAKE_WINDOW_SECS", t.handshake_window_secs),
        ("FAILED_AUTHS_BEFORE_REVOKE", t.failed_auths_before_revoke),
        ("KEYSTROKE_TICK_MS", t.keystroke_tick_ms),
        ("KEYSTROKE_CHAFF_MIN_MS", t.keystroke_chaff_min_ms),
        ("KEYSTROKE_CHAFF_MAX_MS", t.keystroke_chaff_max_ms),
        ("KEYSTROKE_RECORD_BYTES", t.keystroke_record_bytes),
    ] {
        leaves.push((key, PinnedLeaf::Inferred(n.to_string())));
    }
    let mut cascade = Cascade::new();
    cascade.push(Layer::from_typed_pairs(std::iter::once((
        "HYLLA_DATA_DIR".to_owned(),
        PinnedLeaf::Str(data_root.to_string()),
    ))));
    cascade.push(row_layer(leaves));
    Ok(cascade)
}

fn row_layer(leaves: Vec<(&str, PinnedLeaf)>) -> Layer {
    Layer::from_settings_rows(std::iter::once((
        hylla_settings::PHONE_LINK_KEY.to_owned(),
        leaves
            .into_iter()
            .map(|(key, leaf)| (format!("HYLLA_REMOTE_TERMINAL__{key}"), leaf))
            .collect::<Vec<_>>(),
    )))
}

/// The replay ring and broadcast bounds every new terminal is spawned with,
/// taken from the phone-link row. Held apart from the link itself because a
/// terminal opened while the link is off must still be attachable once it is
/// turned on.
#[derive(Default)]
pub struct FanoutBounds(std::sync::RwLock<Cascade>);

impl FanoutBounds {
    /// Follows `link`; `None` (no row) leaves new terminals with no fanout.
    pub fn follow(&self, link: Option<&PhoneLink>) {
        let mut cascade = Cascade::new();
        if let Some(link) = link {
            cascade.push(row_layer(vec![
                (
                    "REPLAY_RING_BYTES",
                    PinnedLeaf::Inferred(link.tuning.replay_ring_bytes.to_string()),
                ),
                (
                    "BROADCAST_CHUNKS",
                    PinnedLeaf::Inferred(link.tuning.broadcast_chunks.to_string()),
                ),
            ]));
        }
        *self
            .0
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = cascade;
    }

    /// What a spawn reads its fanout from.
    pub fn cascade(&self) -> Cascade {
        self.0
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

/// The shipped full-app list, declared on, as the remote server reads it.
#[cfg(test)]
pub(crate) fn full_app_declaration() -> Cascade {
    let link = PhoneLink {
        enabled: true,
        listen: Some("127.0.0.1:4960".to_owned()),
        commands: hylla_settings::shipped_full_app_commands().expect("the list parses"),
        ..hylla_settings::shipped_phone_link().expect("the seed parses")
    };
    cascade(&link, Utf8Path::new("/nonexistent/hylla-phone-link-test")).expect("valid")
}

/// The lookup's clean-up and its slot, driven through a recorder: no test
/// here starts a process or sends a signal.
#[cfg(all(test, unix))]
mod lookup_cleanup_tests {
    use std::collections::VecDeque;
    use std::os::unix::process::ExitStatusExt as _;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use super::*;

    type Poll = std::io::Result<Option<std::process::ExitStatus>>;

    /// A child that answers each poll from a script and records every call.
    struct Recorder {
        polls: VecDeque<Poll>,
        signals_fail: bool,
        calls: Arc<Mutex<Vec<&'static str>>>,
    }

    impl Recorder {
        fn new(polls: Vec<Poll>) -> (Self, Arc<Mutex<Vec<&'static str>>>) {
            let calls = Arc::new(Mutex::new(Vec::new()));
            let recorder = Self {
                polls: polls.into(),
                signals_fail: false,
                calls: Arc::clone(&calls),
            };
            (recorder, calls)
        }

        fn signal(&self, call: &'static str) -> std::io::Result<()> {
            self.calls.lock().expect("calls").push(call);
            if self.signals_fail {
                Err(std::io::Error::other("refused"))
            } else {
                Ok(())
            }
        }
    }

    impl LookupChild for Recorder {
        fn try_wait(&mut self) -> Poll {
            self.calls.lock().expect("calls").push("try_wait");
            self.polls.pop_front().expect("a poll beyond the script")
        }

        fn kill_group(&mut self) -> std::io::Result<()> {
            self.signal("kill_group")
        }

        fn kill(&mut self) -> std::io::Result<()> {
            self.signal("kill")
        }

        fn id(&self) -> u32 {
            4242
        }
    }

    fn running() -> Poll {
        Ok(None)
    }

    fn exited() -> Poll {
        Ok(Some(std::process::ExitStatus::from_raw(0)))
    }

    fn failed() -> Poll {
        Err(std::io::Error::other("no such child"))
    }

    fn said(calls: &Arc<Mutex<Vec<&'static str>>>) -> Vec<&'static str> {
        calls.lock().expect("calls").clone()
    }

    const NONE: Duration = Duration::ZERO;
    const STEP: Duration = Duration::from_millis(1);
    const LONG: Duration = Duration::from_secs(600);

    #[test]
    fn an_exit_seen_is_never_signalled() {
        let (mut child, calls) = Recorder::new(vec![running(), exited()]);
        let settled = settle_lookup(&mut child, LONG, STEP, NONE);
        assert!(matches!(settled, Settled::Exited(status) if status.success()));
        assert_eq!(said(&calls), ["try_wait", "try_wait"]);
    }

    #[test]
    fn a_wait_error_sends_no_parent_signal_and_polls_no_more() {
        let (mut child, calls) = Recorder::new(vec![running(), failed()]);
        let settled = settle_lookup(&mut child, LONG, STEP, LONG);
        assert!(matches!(settled, Settled::Unresolved));
        assert_eq!(said(&calls), ["try_wait", "try_wait"]);
    }

    #[test]
    fn the_deadline_signals_the_group_then_the_child_once_before_any_further_poll() {
        let (mut child, calls) = Recorder::new(vec![running(), running(), exited()]);
        let settled = settle_lookup(&mut child, NONE, STEP, LONG);
        assert!(matches!(settled, Settled::EndedByCleanup));
        assert_eq!(
            said(&calls),
            ["try_wait", "kill_group", "kill", "try_wait", "try_wait"]
        );
    }

    #[test]
    fn cleanup_not_seen_to_exit_within_the_grace_is_unresolved() {
        let (mut child, calls) = Recorder::new(vec![running(), running()]);
        let settled = settle_lookup(&mut child, NONE, STEP, NONE);
        assert!(matches!(settled, Settled::Unresolved));
        assert_eq!(said(&calls), ["try_wait", "kill_group", "kill", "try_wait"]);
    }

    #[test]
    fn cleanup_stops_at_a_failed_poll_and_signals_no_more() {
        let (mut child, calls) = Recorder::new(vec![running(), running(), failed()]);
        let settled = settle_lookup(&mut child, NONE, STEP, LONG);
        assert!(matches!(settled, Settled::Unresolved));
        assert_eq!(
            said(&calls),
            ["try_wait", "kill_group", "kill", "try_wait", "try_wait"]
        );
    }

    #[test]
    fn cleanup_with_both_signals_failed_still_polls_and_is_unresolved() {
        let (mut child, calls) = Recorder::new(vec![running(), running()]);
        child.signals_fail = true;
        let settled = settle_lookup(&mut child, NONE, STEP, NONE);
        assert!(matches!(settled, Settled::Unresolved));
        assert_eq!(said(&calls), ["try_wait", "kill_group", "kill", "try_wait"]);
    }

    fn gone() -> Poll {
        Err(std::io::Error::from_raw_os_error(libc::ECHILD))
    }

    /// A lookup whose CLI is never started: these tests drive the child.
    fn lookup(cli: &str) -> TailscaleLookup {
        TailscaleLookup {
            clis: vec![cli.to_owned()],
            ..hylla_settings::shipped_tailscale_lookup().expect("the seed parses")
        }
    }

    fn run<'a>(lookups: &'a Lookups<Recorder>, of: &TailscaleLookup) -> Reserved<'a, Recorder> {
        match lookups.reserve(of) {
            Turn::Run(reserved) => reserved,
            Turn::Shared(_) => panic!("shared, not run"),
            Turn::Refused(why) => panic!("refused: {why}"),
        }
    }

    fn refused(turn: Turn<'_, Recorder>) -> bool {
        matches!(turn, Turn::Refused(_))
    }

    fn slot_is(lookups: &Lookups<Recorder>, want: fn(&LookupSlot<Recorder>) -> bool) -> bool {
        want(&locked(&lookups.state).slot)
    }

    /// Waits, at most a few seconds, until `ready` holds of `lookups`.
    fn until(lookups: &Lookups<Recorder>, ready: fn(&LookupState<Recorder>) -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !ready(&locked(&lookups.state)) && std::time::Instant::now() < deadline {
            std::thread::sleep(STEP);
        }
    }

    const ANSWER: std::net::Ipv4Addr = std::net::Ipv4Addr::new(100, 64, 0, 9);

    /// The first caller's look, which holds the slot until a second caller
    /// waits on it, then answers.
    fn first_look(
        lookups: &Lookups<Recorder>,
        of: &TailscaleLookup,
        started: &std::sync::atomic::AtomicUsize,
    ) -> Vec<std::net::Ipv4Addr> {
        shared_look(lookups, of, |reserved, _| {
            started.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let (child, _) = Recorder::new(vec![exited()]);
            let child = reserved.hold(child);
            until(lookups, |state| state.waiting > 0);
            assert!(matches!(
                settle_lookup(child, LONG, STEP, NONE),
                Settled::Exited(_)
            ));
            reserved.seen_to_exit();
            Some(vec![ANSWER])
        })
    }

    /// The Pairing panel loads its addresses and its routes at once: both
    /// get the one answer, and only one child is started.
    #[test]
    fn two_lookups_at_once_share_one_child_and_its_answer() {
        let lookups = Lookups::<Recorder>::new();
        let of = lookup("tailscale");
        let started = std::sync::atomic::AtomicUsize::new(0);
        let answers = std::thread::scope(|s| {
            let first = s.spawn(|| first_look(&lookups, &of, &started));
            until(&lookups, |state| {
                matches!(state.slot, LookupSlot::Running { .. })
            });
            let second = s.spawn(|| {
                shared_look(&lookups, &of, |_, _| {
                    started.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    None
                })
            });
            [
                first.join().expect("the first look"),
                second.join().expect("the second look"),
            ]
        });
        assert_eq!(
            (answers, started.into_inner()),
            ([vec![ANSWER], vec![ANSWER]], 1)
        );
        assert!(slot_is(&lookups, |slot| matches!(slot, LookupSlot::Free)));
    }

    /// A look of another lookup is not this caller's answer: it waits for
    /// that look to end, then runs its own.
    #[test]
    fn a_lookup_unlike_the_running_one_waits_then_runs_its_own() {
        let lookups = Lookups::<Recorder>::new();
        let (of, other) = (lookup("tailscale"), lookup("another-tailscale"));
        let started = std::sync::atomic::AtomicUsize::new(0);
        let answers = std::thread::scope(|s| {
            let first = s.spawn(|| first_look(&lookups, &of, &started));
            until(&lookups, |state| {
                matches!(state.slot, LookupSlot::Running { .. })
            });
            let second = s.spawn(|| {
                shared_look(&lookups, &other, |_, _| {
                    started.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    Some(Vec::new())
                })
            });
            [
                first.join().expect("the first look"),
                second.join().expect("the second look"),
            ]
        });
        assert_eq!((answers, started.into_inner()), ([vec![ANSWER], vec![]], 2));
    }

    /// A child kept unresolved ends the look: no further CLI is started, and
    /// the next look is refused once, not once per CLI.
    #[test]
    fn a_kept_child_ends_the_look_and_the_next_is_refused_once() {
        let lookups = Lookups::<Recorder>::new();
        let mut of = lookup("tailscale");
        of.clis.push("another-tailscale".to_owned());
        let mut asked = 0;
        let found = shared_look(&lookups, &of, |reserved, _| {
            asked += 1;
            reserved.hold(Recorder::new(vec![running()]).0);
            None
        });
        assert_eq!((found, asked), (vec![], 1));
        let found = shared_look(&lookups, &of, |_, _| {
            asked += 1;
            None
        });
        assert_eq!((found, asked), (vec![], 1));
    }

    #[test]
    fn a_look_that_started_no_child_frees_the_slot() {
        let lookups = Lookups::<Recorder>::new();
        let of = lookup("tailscale");
        drop(run(&lookups, &of));
        assert!(slot_is(&lookups, |slot| matches!(slot, LookupSlot::Free)));
        drop(run(&lookups, &of));
    }

    #[test]
    fn a_child_seen_to_exit_frees_the_slot() {
        let lookups = Lookups::<Recorder>::new();
        let (child, _) = Recorder::new(Vec::new());
        let mut reserved = run(&lookups, &lookup("tailscale"));
        reserved.hold(child);
        assert!(reserved.seen_to_exit().is_some());
        drop(reserved);
        assert!(slot_is(&lookups, |slot| matches!(slot, LookupSlot::Free)));
    }

    #[test]
    fn an_unresolved_child_closes_the_slot_until_it_is_seen_to_exit_and_is_never_signalled() {
        let lookups = Lookups::<Recorder>::new();
        let of = lookup("tailscale");
        let (child, calls) = Recorder::new(vec![running(), failed(), exited()]);
        let mut reserved = run(&lookups, &of);
        reserved.hold(child);
        drop(reserved);
        assert!(slot_is(&lookups, |slot| matches!(
            slot,
            LookupSlot::Unresolved { .. }
        )));
        assert!(refused(lookups.reserve(&of)), "still running");
        assert!(
            refused(lookups.reserve(&of)),
            "a failed poll keeps it closed"
        );
        assert!(slot_is(&lookups, |slot| matches!(
            slot,
            LookupSlot::Unresolved { .. }
        )));
        let reserved = run(&lookups, &of);
        assert!(slot_is(&lookups, |slot| matches!(
            slot,
            LookupSlot::Running { .. }
        )));
        drop(reserved);
        assert_eq!(said(&calls), ["try_wait", "try_wait", "try_wait"]);
    }

    /// A wait that fails is said once while it keeps failing, is tried again
    /// on each look, and a wait that works again heals the slot.
    #[test]
    fn a_failing_wait_is_said_once_and_tried_again_until_it_heals() {
        let lookups = Lookups::<Recorder>::new();
        let of = lookup("tailscale");
        let (child, calls) = Recorder::new(vec![failed(), failed(), running(), exited()]);
        let failing = |lookups: &Lookups<Recorder>| match &locked(&lookups.state).slot {
            LookupSlot::Unresolved { failing, .. } => Some(*failing),
            _ => None,
        };
        let mut reserved = run(&lookups, &of);
        reserved.hold(child);
        drop(reserved);
        let mut seen = vec![failing(&lookups)];
        for _ in 0..3 {
            assert!(refused(lookups.reserve(&of)));
            seen.push(failing(&lookups));
        }
        assert_eq!(seen, [Some(false), Some(true), Some(true), Some(false)]);
        drop(run(&lookups, &of));
        assert_eq!(said(&calls), ["try_wait"; 4]);
    }

    /// The system says the kept child is no child of this process: it is
    /// gone, so the slot is freed, and it is sent no signal.
    #[test]
    fn a_kept_child_reaped_elsewhere_frees_the_slot_with_no_signal() {
        let lookups = Lookups::<Recorder>::new();
        let of = lookup("tailscale");
        let (child, calls) = Recorder::new(vec![gone()]);
        let mut reserved = run(&lookups, &of);
        reserved.hold(child);
        drop(reserved);
        drop(run(&lookups, &of));
        assert_eq!(said(&calls), ["try_wait"]);
    }

    /// A child reaped elsewhere while the lookup waits, or after its
    /// deadline, is gone: no signal, and no hold on it is kept.
    #[test]
    fn a_child_reaped_elsewhere_is_gone_and_never_signalled() {
        let (mut waiting, before) = Recorder::new(vec![running(), gone()]);
        let (mut cleaning, after) = Recorder::new(vec![running(), gone()]);
        assert!(matches!(
            settle_lookup(&mut waiting, LONG, STEP, LONG),
            Settled::Gone
        ));
        assert!(matches!(
            settle_lookup(&mut cleaning, NONE, STEP, LONG),
            Settled::Gone
        ));
        assert_eq!(said(&before), ["try_wait", "try_wait"]);
        assert_eq!(said(&after), ["try_wait", "kill_group", "kill", "try_wait"]);
    }

    /// A poll longer than the time left is cut to it, so the deadline holds.
    #[test]
    fn the_sleep_before_the_deadline_is_cut_to_the_time_left() {
        let (mut child, _) = Recorder::new(vec![running(), running(), exited()]);
        let started = std::time::Instant::now();
        let settled = settle_lookup(
            &mut child,
            Duration::from_millis(20),
            Duration::from_secs(3),
            LONG,
        );
        assert!(matches!(settled, Settled::EndedByCleanup));
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn an_unwind_while_a_child_is_held_puts_it_in_the_slot() {
        let lookups = Lookups::<Recorder>::new();
        let of = lookup("tailscale");
        let (child, calls) = Recorder::new(Vec::new());
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut reserved = run(&lookups, &of);
            reserved.hold(child);
            panic!("the lookup failed part way");
        }));
        assert!(unwound.is_err());
        assert!(slot_is(&lookups, |slot| matches!(
            slot,
            LookupSlot::Unresolved { .. }
        )));
        assert!(said(&calls).is_empty());
    }

    #[test]
    fn group_operand_refuses_numbers_that_name_other_targets() {
        for refused in [0, 1, u32::MAX, i32::MAX.unsigned_abs() + 1] {
            assert_eq!(group_operand(refused), None, "{refused}");
        }
        assert_eq!(group_operand(2), Some(2));
        assert_eq!(group_operand(i32::MAX.unsigned_abs()), Some(i32::MAX));
    }
}

/// The drain of a lookup's answer, through a scripted pipe and through small
/// pipes made in the test: no test here starts a process or sends a signal.
#[cfg(all(test, unix))]
mod lookup_drain_tests {
    use std::collections::VecDeque;
    use std::io::Write as _;

    use super::*;

    /// One scripted answer of `read`.
    enum Step {
        /// These bytes, as many as the caller has room for; the rest follow.
        Bytes(Vec<u8>),
        /// The end of the pipe.
        End,
        /// A failure with this error number.
        Errno(i32),
    }

    /// A pipe that answers each read from a script and counts the reads.
    struct Scripted {
        flag_fails: bool,
        steps: VecDeque<Step>,
        reads: usize,
    }

    impl Scripted {
        fn new(steps: Vec<Step>) -> Self {
            Self {
                flag_fails: false,
                steps: steps.into(),
                reads: 0,
            }
        }
    }

    impl AnswerPipe for Scripted {
        fn set_nonblocking(&mut self) -> std::io::Result<()> {
            if self.flag_fails {
                Err(std::io::Error::from_raw_os_error(libc::EBADF))
            } else {
                Ok(())
            }
        }

        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.reads += 1;
            match self.steps.pop_front().expect("a read beyond the script") {
                Step::Bytes(mut bytes) => {
                    let n = bytes.len().min(buf.len());
                    buf[..n].copy_from_slice(&bytes[..n]);
                    let rest = bytes.split_off(n);
                    if !rest.is_empty() {
                        self.steps.push_front(Step::Bytes(rest));
                    }
                    Ok(n)
                }
                Step::End => Ok(0),
                Step::Errno(code) => Err(std::io::Error::from_raw_os_error(code)),
            }
        }
    }

    fn interrupted(times: usize) -> impl Iterator<Item = Step> {
        std::iter::repeat_with(|| Step::Errno(libc::EINTR)).take(times)
    }

    #[test]
    fn bytes_then_would_block_are_the_answer() {
        let mut pipe = Scripted::new(vec![
            Step::Bytes(b"100.64.0.1\n".to_vec()),
            Step::Errno(libc::EAGAIN),
        ]);
        assert_eq!(drain_answer(&mut pipe).expect("an answer"), b"100.64.0.1\n");
        assert_eq!(pipe.reads, 2);
    }

    #[test]
    fn bytes_buffered_behind_a_closed_writer_are_taken_before_the_end() {
        let mut pipe = Scripted::new(vec![
            Step::Bytes(b"100.64".to_vec()),
            Step::Bytes(b".0.1\n".to_vec()),
            Step::End,
        ]);
        assert_eq!(drain_answer(&mut pipe).expect("an answer"), b"100.64.0.1\n");
    }

    #[test]
    fn an_empty_pipe_that_would_block_is_an_empty_answer() {
        let mut pipe = Scripted::new(vec![Step::Errno(libc::EAGAIN)]);
        assert!(drain_answer(&mut pipe).expect("an answer").is_empty());
        assert_eq!(pipe.reads, 1);
    }

    #[test]
    fn exactly_the_cap_is_accepted() {
        for last in [Step::Errno(libc::EAGAIN), Step::End] {
            let mut pipe = Scripted::new(vec![Step::Bytes(vec![b'1'; LOOKUP_ANSWER_CAP]), last]);
            let answer = drain_answer(&mut pipe).expect("the cap itself is allowed");
            assert_eq!(answer.len(), LOOKUP_ANSWER_CAP);
        }
    }

    #[test]
    fn one_byte_past_the_cap_refuses_the_whole_answer_and_reads_no_more() {
        let mut pipe = Scripted::new(vec![
            Step::Bytes(vec![b'1'; LOOKUP_ANSWER_CAP]),
            Step::Bytes(vec![b'1'; 10]),
        ]);
        assert!(drain_answer(&mut pipe).is_err());
        // The cap, then the one byte past it; the nine bytes left are never asked for.
        assert_eq!(pipe.reads, 2);
        assert!(matches!(pipe.steps.front(), Some(Step::Bytes(rest)) if rest.len() == 9));
    }

    #[test]
    fn eight_interrupted_reads_over_the_whole_drain_are_tried_again() {
        let mut steps: Vec<Step> = interrupted(4).collect();
        steps.push(Step::Bytes(b"100.64.0.1\n".to_vec()));
        steps.extend(interrupted(4));
        steps.push(Step::Bytes(b"100.64.0.2\n".to_vec()));
        steps.push(Step::End);
        let mut pipe = Scripted::new(steps);
        assert_eq!(
            drain_answer(&mut pipe).expect("an answer"),
            b"100.64.0.1\n100.64.0.2\n"
        );
    }

    #[test]
    fn a_ninth_interrupted_read_fails_though_bytes_came_between() {
        let mut steps: Vec<Step> = interrupted(4).collect();
        steps.push(Step::Bytes(b"100.64.0.1\n".to_vec()));
        steps.extend(interrupted(5));
        let mut pipe = Scripted::new(steps);
        assert!(drain_answer(&mut pipe).is_err());
        assert!(
            pipe.steps.is_empty(),
            "the ninth was read, and nothing after"
        );
    }

    #[test]
    fn a_failed_read_after_some_bytes_gives_none_of_them() {
        let mut pipe = Scripted::new(vec![
            Step::Bytes(b"100.64.0.1\n".to_vec()),
            Step::Errno(libc::EIO),
        ]);
        assert!(drain_answer(&mut pipe).is_err());
    }

    #[test]
    fn a_flag_that_cannot_be_set_reads_nothing() {
        let mut pipe = Scripted::new(vec![Step::Bytes(b"100.64.0.1\n".to_vec())]);
        pipe.flag_fails = true;
        assert!(drain_answer(&mut pipe).is_err());
        assert_eq!(pipe.reads, 0);
    }

    // The four below use a real pipe with a few bytes already written. Each
    // ends only if the drain does not wait for the writer.

    #[test]
    fn a_pipe_with_bytes_and_an_open_writer_gives_them_without_waiting() {
        let (reader, mut writer) = std::io::pipe().expect("a pipe");
        writer.write_all(b"100.64.0.1\n").expect("written");
        let answer = drain_answer(&mut OwnedAnswer(reader)).expect("an answer");
        assert_eq!(answer, b"100.64.0.1\n");
        drop(writer);
    }

    #[test]
    fn a_pipe_with_bytes_and_a_closed_writer_gives_them() {
        let (reader, mut writer) = std::io::pipe().expect("a pipe");
        writer.write_all(b"100.64.0.1\n").expect("written");
        drop(writer);
        let answer = drain_answer(&mut OwnedAnswer(reader)).expect("an answer");
        assert_eq!(answer, b"100.64.0.1\n");
    }

    #[test]
    fn an_empty_pipe_with_an_open_writer_gives_nothing_without_waiting() {
        let (reader, writer) = std::io::pipe().expect("a pipe");
        let answer = drain_answer(&mut OwnedAnswer(reader)).expect("an answer");
        assert!(answer.is_empty());
        drop(writer);
    }

    #[test]
    fn an_empty_pipe_with_a_closed_writer_gives_nothing() {
        let (reader, writer) = std::io::pipe().expect("a pipe");
        drop(writer);
        let answer = drain_answer(&mut OwnedAnswer(reader)).expect("an answer");
        assert!(answer.is_empty());
    }

    #[test]
    fn an_answer_is_its_address_lines_and_any_other_line_is_dropped() {
        assert_eq!(
            answer_addresses("100.64.0.1\n not an address\n  100.64.0.2 \n\n"),
            [
                std::net::Ipv4Addr::new(100, 64, 0, 1),
                std::net::Ipv4Addr::new(100, 64, 0, 2)
            ]
        );
        assert!(answer_addresses("").is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::remote;

    fn on(listen: &str) -> PhoneLink {
        PhoneLink {
            enabled: true,
            listen: Some(listen.to_owned()),
            ..hylla_settings::shipped_phone_link().expect("seed parses")
        }
    }

    fn root() -> &'static Utf8Path {
        Utf8Path::new("/nonexistent/hylla-phone-link-test")
    }

    fn commands(cascade: &Cascade) -> String {
        cascade
            .resolve::<String>(remote::COMMANDS_KEY)
            .expect("declared")
            .value
    }

    #[test]
    fn an_empty_command_list_grants_viewing_and_typing_and_nothing_that_starts_a_process() {
        let cascade = cascade(&on("127.0.0.1:4960"), root()).expect("valid");
        assert_eq!(commands(&cascade), VIEW_AND_TYPE.join(","));
        for starts in ["pty_open", "shell_run_command", "lsp_spawn"] {
            assert!(
                !commands(&cascade).split(',').any(|c| c == starts),
                "{starts}"
            );
        }
    }

    /// A fresh phone paints the desktop's terminals in the desktop's theme,
    /// so reading it needs no declaration; changing it still does.
    #[test]
    fn an_empty_command_list_reads_the_theme_and_never_changes_it() {
        let cascade = cascade(&on("127.0.0.1:4960"), root()).expect("valid");
        let granted = commands(&cascade);
        let has = |c: &str| granted.split(',').any(|g| g == c);
        assert_eq!(
            (
                has("theme_authority_snapshot"),
                has("theme_authority_mutate")
            ),
            (true, false)
        );
    }

    /// A phone names its computer from the first screen after pairing,
    /// whatever the list holds: refused the name, it would call the
    /// computer a second way until a list that grants it.
    #[test]
    fn an_empty_command_list_lets_the_phone_name_the_computer() {
        let cascade = cascade(&on("127.0.0.1:4960"), root()).expect("valid");
        assert!(
            commands(&cascade).split(',').any(|c| c == "desktop_name"),
            "{}",
            commands(&cascade)
        );
    }

    /// "Allow the whole app" is one click, so it must still keep out what no
    /// phone should hold: secrets, detaching or reaping every terminal, and the
    /// desktop's own controls over the link.
    #[test]
    fn the_full_app_list_keeps_out_secrets_the_reaper_and_the_links_own_controls() {
        let listed = commands(&full_app_declaration());
        let listed: Vec<&str> = listed.split(',').collect();
        let admits = |cmd: &str| {
            listed.iter().any(|entry| match entry.strip_suffix("|*") {
                Some(prefix) => cmd.strip_prefix(prefix).is_some_and(|r| r.starts_with('|')),
                None => *entry == cmd,
            })
        };
        let kept_out = [
            "secrets_get",
            "secrets_get_all",
            "pty_detach_all",
            "pty_shells_read",
            "pty_reap_unclaimed",
            "pty_reattach",
            "open_settings_window",
            "remote_pairing_show",
            "remote_device_revoke",
            "remote_link_rotate",
            "remote_pairing_decide",
            "remote_pair_requests",
            "remote_pairing_panel",
            "remote_pairing_offering",
            "remote_pair_answered_in",
            "remote_link_settings_show",
            "remote_link_settings_save",
            "remote_link_addresses",
            "remote_link_routes_show",
            "remote_link_routes_save",
            "remote_link_network_check_show",
            "remote_link_network_check_save",
            "remote_set_paused",
            "remote_paused",
            "remote_connections",
            "plugin:process|restart",
        ];
        assert_eq!(
            (
                ["pty_open", "remote_pty_attach", "plugin:event|listen"].map(admits),
                kept_out
                    .iter()
                    .copied()
                    .filter(|c| admits(c))
                    .collect::<Vec<_>>(),
            ),
            ([true, true, true], Vec::<&str>::new())
        );
    }

    #[test]
    fn fanout_bounds_follow_the_row_whether_or_not_the_link_is_on() {
        let bounds = FanoutBounds::default();
        let before = crate::modules::pty::fanout::FanoutLimits::declared(&bounds.cascade());
        bounds.follow(Some(&PhoneLink {
            enabled: false,
            ..on("127.0.0.1:4960")
        }));
        let after = crate::modules::pty::fanout::FanoutLimits::declared(&bounds.cascade())
            .expect("valid")
            .expect("declared");
        assert_eq!(
            (
                before.expect("valid"),
                after.ring_bytes,
                after.broadcast_chunks
            ),
            (None, 2_097_152, 256)
        );
    }

    #[cfg(unix)]
    #[test]
    fn an_interface_need_not_be_a_route_candidate_to_hold_an_address() {
        // Loopback is on this machine but never offered as a phone network.
        assert_eq!(interface_holds(std::net::Ipv4Addr::LOCALHOST), Some(true));
    }

    fn ip(s: &str) -> std::net::Ipv4Addr {
        s.parse().expect("ipv4")
    }

    #[test]
    fn only_tailnet_and_private_addresses_are_ever_offered() {
        let tailnet = [ip("100.64.0.1")];
        let kind = |s: &str| address_kind(ip(s), &tailnet);
        assert_eq!(
            [
                "100.64.0.1",
                "100.127.255.254",
                "100.63.0.1",
                "100.128.0.1",
                "192.168.1.20",
                "10.0.0.5",
                "172.16.4.4",
                "0.0.0.0",
                "127.0.0.1",
                "8.8.8.8",
                "169.254.1.1",
            ]
            .map(kind),
            [
                Some(AddressKind::Tailscale),
                Some(AddressKind::Other),
                None,
                None,
                Some(AddressKind::Lan),
                Some(AddressKind::Lan),
                Some(AddressKind::Lan),
                None,
                None,
                None,
                None,
            ]
        );
    }

    /// An ISP's carrier NAT hands out the same range, so the range alone is
    /// never called Tailscale.
    #[test]
    fn a_shared_range_address_is_tailscale_only_when_tailscale_lists_it() {
        let cgnat = ip("100.72.3.4");
        assert_eq!(
            (
                address_kind(cgnat, &[]),
                address_kind(cgnat, &[cgnat]),
                choices_from(
                    [ip("192.168.1.20"), cgnat, cgnat],
                    &[cgnat],
                    &shipped_order()
                ),
            ),
            (
                Some(AddressKind::Other),
                Some(AddressKind::Tailscale),
                vec![
                    AddressChoice {
                        kind: AddressKind::Tailscale,
                        ip: cgnat,
                        take: true,
                    },
                    AddressChoice {
                        kind: AddressKind::Lan,
                        ip: ip("192.168.1.20"),
                        take: true,
                    },
                ],
            )
        );
    }

    fn shipped_order() -> AddressOrder {
        hylla_settings::shipped_address_order().expect("the seed parses")
    }

    /// The order is the declaration's: home network first when declared so,
    /// and a kind it leaves out is offered last and never taken unasked.
    #[test]
    fn choices_follow_the_declared_order_and_only_listed_kinds_are_taken() {
        let (tailnet, lan, shared) = (ip("100.72.3.4"), ip("192.168.1.20"), ip("100.99.0.1"));
        let found = [shared, tailnet, lan];
        let seen = |order: &[AddressPreference]| {
            choices_from(found, &[tailnet], &order.to_vec())
                .iter()
                .map(|c| (c.kind, c.take))
                .collect::<Vec<_>>()
        };
        use AddressKind::{Lan, Other, Tailscale};
        assert_eq!(
            (
                seen(&shipped_order()),
                seen(&[AddressPreference::Lan, AddressPreference::Tailscale]),
                seen(&[]),
            ),
            (
                vec![(Tailscale, true), (Lan, true), (Other, false)],
                vec![(Lan, true), (Tailscale, true), (Other, false)],
                vec![(Other, false), (Tailscale, false), (Lan, false)],
            )
        );
    }

    /// Every address on a route is a candidate at the listen's port, the listen first; shared
    /// space Tailscale does not claim is on no route. A lost home address keeps only
    /// the tailnet as an alternative; loopback does not opt in to another network.
    #[test]
    fn the_candidates_are_the_listen_then_every_address_on_a_route() {
        let (tailnet, lan, shared) = (ip("100.72.3.4"), ip("192.168.1.20"), ip("100.99.0.1"));
        let choices = choices_from([tailnet, lan, shared], &[tailnet], &shipped_order());
        let at = |ip: std::net::Ipv4Addr| std::net::SocketAddr::from((ip, 4960));
        let of = |listen| candidates(listen, &choices);
        assert_eq!(
            [
                of(at(tailnet)),
                of(at(lan)),
                of(at(shared)),
                of(at(ip("192.168.9.9"))),
                of(at(ip("127.0.0.1"))),
            ],
            [
                vec![
                    (at(tailnet), Some(Route::Tailscale)),
                    (at(lan), Some(Route::Lan))
                ],
                vec![
                    (at(lan), Some(Route::Lan)),
                    (at(tailnet), Some(Route::Tailscale))
                ],
                vec![
                    (at(shared), None),
                    (at(tailnet), Some(Route::Tailscale)),
                    (at(lan), Some(Route::Lan))
                ],
                vec![
                    (at(ip("192.168.9.9")), None),
                    (at(tailnet), Some(Route::Tailscale)),
                ],
                vec![(at(ip("127.0.0.1")), None)],
            ]
        );
    }

    /// Only a wanted route is listened on, the declared listen included; with nothing in use,
    /// nothing at all is. Loopback, which no network reaches, is listened on while in use; an
    /// address on no route never is.
    #[test]
    fn only_a_wanted_route_is_listened_on_and_the_listen_is_no_exception() {
        let (tailnet, lan, shared) = (ip("100.72.3.4"), ip("192.168.1.20"), ip("100.99.0.1"));
        let at = |ip: std::net::Ipv4Addr| std::net::SocketAddr::from((ip, 4960));
        let all = [
            (at(lan), Some(Route::Lan)),
            (at(tailnet), Some(Route::Tailscale)),
            (at(shared), None),
        ];
        let loopback = [(at(ip("127.0.0.1")), None)];
        let both = [Route::Lan, Route::Tailscale];
        assert_eq!(
            [
                listen_set(&all, &both, true),
                listen_set(&all, &[Route::Tailscale], true),
                listen_set(&all, &[], true),
                listen_set(&all, &[], false),
                listen_set(&loopback, &[], true),
                listen_set(&loopback, &both, false),
            ],
            [
                vec![at(lan), at(tailnet)],
                vec![at(tailnet)],
                vec![],
                vec![],
                vec![at(ip("127.0.0.1"))],
                vec![],
            ]
        );
    }

    /// A device lists the served addresses on its own routes, preferred first, and nothing
    /// served for a route it does not have.
    #[test]
    fn a_device_dials_its_own_routes_in_its_own_order() {
        let (tailnet, lan) = (ip("100.72.3.4"), ip("192.168.1.20"));
        let at = |ip: std::net::Ipv4Addr| std::net::SocketAddr::from((ip, 4960));
        let served = vec![(at(tailnet), Route::Tailscale), (at(lan), Route::Lan)];
        assert_eq!(
            (
                listing(&served, &[Route::Lan, Route::Tailscale]),
                listing(&served, &[Route::Tailscale, Route::Lan]),
                listing(&served, &[Route::Tailscale]),
            ),
            (
                vec![at(lan), at(tailnet)],
                vec![at(tailnet), at(lan)],
                vec![at(tailnet)],
            )
        );
    }

    /// A device is admitted only on a network it chose, a pairing only on one the next pairing
    /// offers; an address on no network, and any network while no choice can be read, admit
    /// nobody. Loopback is no network. Each refusal names why, for the desktop's log.
    #[test]
    fn the_book_admits_a_device_only_on_a_network_it_chose() {
        let (tailnet, lan): (std::net::SocketAddr, std::net::SocketAddr) = (
            "100.72.3.4:4960".parse().expect("addr"),
            "192.168.1.20:4960".parse().expect("addr"),
        );
        let stray: std::net::SocketAddr = "10.9.9.9:4960".parse().expect("addr");
        let loopback: std::net::SocketAddr = "127.0.0.1:4960".parse().expect("addr");
        let served = vec![(tailnet, Route::Tailscale), (lan, Route::Lan)];
        let book = RouteBook::default();
        book.set(served.clone(), None);
        let unreadable = book.admits(lan, Some("d1"));
        book.set(
            served,
            Some(PhoneLinkRoutes {
                next: vec![Route::Lan],
                devices: [("d1".to_owned(), vec![Route::Tailscale])].into(),
            }),
        );
        let not_chosen = |device: Option<&str>, route, arrived| {
            Err(OffRoute::NotChosen {
                device: device.map(str::to_owned),
                route,
                arrived,
            })
        };
        // A code nobody shows pairs nothing, on loopback too.
        let unshown = [book.admits(lan, None), book.admits(loopback, None)];
        book.set_code_shown(true);
        assert_eq!(
            unshown,
            [
                Err(OffRoute::CodeNotShown { arrived: lan }),
                Err(OffRoute::CodeNotShown { arrived: loopback }),
            ]
        );
        assert_eq!(
            [
                unreadable,
                book.admits(tailnet, Some("d1")),
                book.admits(lan, Some("d1")),
                book.admits(lan, None),
                book.admits(tailnet, None),
                book.admits(lan, Some("older")),
                book.admits(stray, Some("d1")),
                book.admits(loopback, Some("d1")),
                book.admits(loopback, None),
            ],
            [
                Err(OffRoute::Unreadable { arrived: lan }),
                Ok(()),
                not_chosen(Some("d1"), Route::Lan, lan),
                Ok(()),
                not_chosen(None, Route::Tailscale, tailnet),
                Ok(()),
                Err(OffRoute::Unrouted { arrived: stray }),
                Ok(()),
                Ok(()),
            ]
        );
    }

    /// The book answers each device from its own row, falls back to the next pairing's routes
    /// for a device paired before rows existed, and answers nothing while no row is readable.
    #[test]
    fn the_route_book_answers_each_device_from_its_own_row() {
        let (tailnet, lan) = (
            "100.72.3.4:4960".parse().expect("addr"),
            "192.168.1.20:4960".parse().expect("addr"),
        );
        let book = RouteBook::default();
        let unread = book.for_device("d1");
        book.set(
            vec![(tailnet, Route::Tailscale), (lan, Route::Lan)],
            Some(PhoneLinkRoutes {
                next: vec![Route::Lan, Route::Tailscale],
                devices: [("d1".to_owned(), vec![Route::Tailscale])].into(),
            }),
        );
        assert_eq!(
            (unread, book.for_device("d1"), book.for_device("older")),
            (vec![], vec![tailnet], vec![lan, tailnet])
        );
    }

    #[test]
    fn further_addresses_reach_the_cascade_as_one_declared_list() {
        let mut cascade = cascade(&on("192.168.1.20:4960"), root()).expect("valid");
        let before = cascade
            .resolve_optional::<String>(remote::ALSO_BIND_KEY)
            .expect("reads")
            .is_none();
        with_also_bind(
            &mut cascade,
            &[
                "100.72.3.4:4960".parse().expect("addr"),
                "10.0.0.7:4960".parse().expect("addr"),
            ],
        );
        assert_eq!(
            (
                before,
                cascade
                    .resolve::<String>(remote::ALSO_BIND_KEY)
                    .expect("declared")
                    .value
            ),
            (true, "100.72.3.4:4960,10.0.0.7:4960".to_owned())
        );
    }

    /// For a fake CLI that answers: a fresh script's first exec can be held
    /// by the OS's scan for seconds under load, and an answer ends the wait.
    const PATIENT_MS: u64 = 30_000;

    /// A fake `tailscale` in a temp dir running `body`; the dir must outlive use.
    /// macOS has already started it once, without running `body`, so a
    /// lookup's wait bounds the lookup, not the OS's check of a new file.
    fn fake_cli(body: &str) -> (tempfile::TempDir, String) {
        use hylla_test_support::warm_up::{admit, ADMIT_ARG, SCRIPT_ADMIT_LINE};
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().expect("a temp dir");
        let cli = dir.path().join("tailscale");
        std::fs::write(&cli, format!("#!/bin/sh\n{SCRIPT_ADMIT_LINE}{body}\n"))
            .expect("the script");
        std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        admit(&cli, &[ADMIT_ARG]);
        let path = cli.to_str().expect("utf-8").to_owned();
        (dir, path)
    }

    /// The declared wait, and nothing else, bounds a CLI that never answers:
    /// two different waits must each be honoured, which no single compiled
    /// value can do.
    #[test]
    fn a_tailscale_cli_that_hangs_is_given_up_on_at_the_declared_wait() {
        let (_dir, cli) = fake_cli("exec sleep 30");
        let give_up_after = |wait_ms: u64| {
            let lookup = TailscaleLookup {
                wait_ms: std::num::NonZeroU64::new(wait_ms).expect("non-zero"),
                poll_ms: std::num::NonZeroU64::new(10).expect("non-zero"),
                clis: vec![cli.clone()],
                route_probes: vec![],
                route_claim: None,
            };
            let started = std::time::Instant::now();
            let found = tailnet_ips(&lookup);
            (found, started.elapsed())
        };
        let ms = std::time::Duration::from_millis;

        let (short_found, short) = give_up_after(150);
        let (long_found, long) = give_up_after(1_200);

        assert!(
            short_found.is_empty()
                && long_found.is_empty()
                && (ms(150)..ms(1_200)).contains(&short)
                && long >= ms(1_200),
            "150ms wait took {short:?}, 1200ms wait took {long:?}"
        );
    }

    /// Tailscale's CLI ships as a wrapper script that runs the real binary
    /// without `exec`, so killing only the spawned process orphans the CLI.
    /// This fake does the same: its inner shell records its own pid, then
    /// becomes the hanging "CLI".
    #[test]
    fn a_hanging_cli_behind_a_wrapper_leaves_nothing_running() {
        let pid_dir = tempfile::tempdir().expect("a temp dir");
        let pid_file = pid_dir.path().join("cli.pid");
        let (_dir, cli) = fake_cli(&format!(
            "sh -c 'echo $$ > \"{}\"; exec sleep 30'",
            pid_file.display()
        ));
        assert!(!pid_file.exists(), "the warm-up start ran the CLI");
        let lookup = TailscaleLookup {
            wait_ms: std::num::NonZeroU64::new(2_000).expect("non-zero"),
            poll_ms: std::num::NonZeroU64::new(10).expect("non-zero"),
            clis: vec![cli],
            route_probes: vec![],
            route_claim: None,
        };
        let found = tailnet_ips(&lookup);
        let pid: libc::pid_t = std::fs::read_to_string(&pid_file)
            .expect("the inner CLI started before the wait ran out")
            .trim()
            .parse()
            .expect("a pid");
        // A killed process stays a zombie until launchd reaps it.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let alive = |pid| unsafe { libc::kill(pid, 0) } == 0;
        while alive(pid) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let survived = alive(pid);
        if survived {
            // Never leave the leak behind for the next test run.
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
        assert_eq!((found, survived), (vec![], false));
    }

    /// How the owner stand-in ends while its lookup hangs.
    const OWNER_END_ENV: &str = "HYLLA_TEST_LOOKUP_OWNER_END";
    const OWNER_CLI_ENV: &str = "HYLLA_TEST_LOOKUP_OWNER_CLI";
    const OWNER_PID_FILE_ENV: &str = "HYLLA_TEST_LOOKUP_OWNER_PID_FILE";

    /// Not a test: the app stand-in the two owner tests run in a process of
    /// its own, because only a separate process can quit or be SIGKILLed
    /// while its lookup hangs. Ignored so a normal run reports it skipped.
    #[test]
    #[ignore = "run by the lookup-owner tests as their app stand-in"]
    fn lookup_owner_stand_in() {
        let (Ok(end), Ok(cli), Ok(pid_file)) = (
            std::env::var(OWNER_END_ENV),
            std::env::var(OWNER_CLI_ENV),
            std::env::var(OWNER_PID_FILE_ENV),
        ) else {
            panic!("run only by the lookup-owner tests");
        };
        let lookup = TailscaleLookup {
            // Far past every bound below, so only the owner's end can stop it.
            wait_ms: std::num::NonZeroU64::new(600_000).expect("non-zero"),
            poll_ms: std::num::NonZeroU64::new(10).expect("non-zero"),
            clis: vec![cli],
            route_probes: vec![],
            route_claim: None,
        };
        std::thread::spawn(move || tailnet_ips(&lookup));
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(PATIENT_MS);
        while !std::path::Path::new(&pid_file).exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        match end.as_str() {
            // A normal quit: the process exits with the lookup thread still
            // waiting, as the app does when it is closed mid-lookup.
            "quit" => std::process::exit(0),
            // The test SIGKILLs this process; park until it does.
            _ => std::thread::sleep(std::time::Duration::from_secs(600)),
        }
    }

    /// How long a hung CLI may outlive its owner: the kernel closes a dead
    /// process's files at once, so this is only scheduling slack.
    const OWNER_GONE_BOUND: std::time::Duration = std::time::Duration::from_secs(5);

    /// Runs the stand-in, ends it by `end`, and says whether the hung inner
    /// CLI was still running `OWNER_GONE_BOUND` after its owner was gone.
    fn cli_outlives_owner(end: &str) -> bool {
        let pid_dir = tempfile::tempdir().expect("a temp dir");
        let pid_file = pid_dir.path().join("cli.pid");
        // A wrapper that runs the hanging "CLI" without exec, as Tailscale's
        // shipped script does.
        let (_dir, cli) = fake_cli(&format!(
            "sh -c 'echo $$ > \"{}\"; exec sleep 60'",
            pid_file.display()
        ));
        let name = module_path!()
            .split_once("::")
            .map(|(_, rest)| format!("{rest}::lookup_owner_stand_in"))
            .expect("a crate-qualified module path");
        let mut owner = std::process::Command::new(std::env::current_exe().expect("this binary"))
            .args([name.as_str(), "--exact", "--ignored", "--nocapture"])
            .env(OWNER_END_ENV, end)
            .env(OWNER_CLI_ENV, &cli)
            .env(OWNER_PID_FILE_ENV, &pid_file)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("the stand-in starts");
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(PATIENT_MS);
        let pid = loop {
            if let Some(pid) = std::fs::read_to_string(&pid_file)
                .ok()
                .and_then(|s| s.trim().parse::<libc::pid_t>().ok())
            {
                break pid;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the stand-in's CLI never started"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        if end != "quit" {
            owner.kill().expect("SIGKILL the stand-in");
        }
        let status = owner.wait().expect("the stand-in ends");
        assert!(
            end != "quit" || status.success(),
            "the stand-in did not quit cleanly: {status:?}"
        );
        let alive = |pid| unsafe { libc::kill(pid, 0) } == 0;
        let gone_by = std::time::Instant::now() + OWNER_GONE_BOUND;
        while alive(pid) && std::time::Instant::now() < gone_by {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let survived = alive(pid);
        if survived {
            // Never leave the leak behind for the next test run.
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
        survived
    }

    /// The app quits while a lookup hangs: the CLI must not keep running.
    #[test]
    fn quitting_during_a_hung_lookup_leaves_no_cli_running() {
        assert!(!cli_outlives_owner("quit"), "the hung CLI outlived a quit");
    }

    /// The app is SIGKILLed while a lookup hangs, so none of its code runs
    /// after: the CLI must still be gone within the bound.
    #[test]
    fn a_sigkilled_app_leaves_no_hung_cli_past_the_bound() {
        assert!(
            !cli_outlives_owner("kill"),
            "the hung CLI outlived a SIGKILLed owner by {OWNER_GONE_BOUND:?}"
        );
    }

    fn claim() -> RouteClaim {
        hylla_settings::shipped_tailscale_lookup()
            .expect("the seed parses")
            .route_claim
            .expect("the seed declares a route claim")
    }

    /// The tailnet probe and the default-route probe, leaving from `tailnet`
    /// and `default`, as the shipped claim names them.
    fn sources(
        tailnet: Option<std::net::Ipv4Addr>,
        default: Option<std::net::Ipv4Addr>,
    ) -> Vec<(std::net::SocketAddrV4, Option<std::net::Ipv4Addr>)> {
        let claim = claim();
        vec![
            (claim.tailnet_probe, tailnet),
            (claim.default_probe, default),
        ]
    }

    /// The CLI hangs, so it lists nothing; the tailnet route still leaves from
    /// a shared-space address the default route does not, which only Tailscale
    /// does. That address is Tailscale and a route a phone may use.
    #[test]
    fn a_tailnet_route_names_tailscale_when_the_cli_lists_nothing() {
        let (tailnet, lan) = (ip("100.109.253.88"), ip("192.168.1.81"));
        let choices = choices_seen(
            vec![],
            &sources(Some(tailnet), Some(lan)),
            Some(&claim()),
            &shipped_order(),
        );
        let listen = std::net::SocketAddr::from((tailnet, 4960));
        assert_eq!(
            (
                choices.iter().find(|c| c.ip == tailnet).map(|c| c.kind),
                candidates(listen, &choices)[0].1,
            ),
            (Some(AddressKind::Tailscale), Some(Route::Tailscale))
        );
    }

    /// An ISP's carrier NAT puts the default route itself in shared space:
    /// both probes leave from one address, which stays on no route. With no
    /// claim declared, or a tailnet route outside shared space, nothing is
    /// claimed either.
    #[test]
    fn carrier_nat_or_no_declared_claim_names_nothing_tailscale() {
        let (cgnat, lan) = (ip("100.72.3.4"), ip("192.168.1.81"));
        let at = |ip: std::net::Ipv4Addr| std::net::SocketAddr::from((ip, 4960));
        let seen = |sources: &[_], claim: Option<&RouteClaim>, listen| {
            let choices = choices_seen(vec![], sources, claim, &shipped_order());
            (
                choices.iter().find(|c| at(c.ip) == listen).map(|c| c.kind),
                candidates(listen, &choices)[0].1,
            )
        };
        let claim = claim();
        assert_eq!(
            [
                seen(&sources(Some(cgnat), Some(cgnat)), Some(&claim), at(cgnat)),
                seen(&sources(Some(cgnat), Some(lan)), None, at(cgnat)),
                seen(
                    &sources(Some(lan), Some(ip("10.0.0.5"))),
                    Some(&claim),
                    at(lan)
                ),
            ],
            [
                (Some(AddressKind::Other), None),
                (Some(AddressKind::Other), None),
                (Some(AddressKind::Lan), Some(Route::Lan)),
            ]
        );
    }

    /// Where to look is declared: with no CLI and no route probe, nothing is
    /// found, however many networks this machine has.
    #[test]
    fn an_empty_lookup_probes_nothing() {
        let lookup = TailscaleLookup {
            clis: vec![],
            route_probes: vec![],
            ..hylla_settings::shipped_tailscale_lookup().expect("the seed parses")
        };
        assert_eq!(address_choices_with(&lookup, &shipped_order()), vec![]);
    }

    #[test]
    fn a_tailscale_cli_that_answers_is_read() {
        let (_dir, cli) = fake_cli("echo 100.64.0.9");
        let lookup = TailscaleLookup {
            clis: vec!["/nonexistent/tailscale".to_owned(), cli],
            wait_ms: std::num::NonZeroU64::new(PATIENT_MS).expect("non-zero"),
            ..hylla_settings::shipped_tailscale_lookup().expect("the seed parses")
        };

        assert_eq!(tailnet_ips(&lookup), vec![ip("100.64.0.9")]);
    }

    /// A fake CLI, so the suite never runs this machine's real Tailscale; the
    /// shipped route probes still read this machine's routes, which only
    /// consults the routing table. No route claim: this machine's own tailnet
    /// route would name a second Tailscale address the CLI never listed.
    #[test]
    fn every_detected_choice_is_classified_unique_and_tailscale_first() {
        let (_dir, cli) = fake_cli("echo 100.64.0.9");
        let lookup = TailscaleLookup {
            clis: vec![cli],
            wait_ms: std::num::NonZeroU64::new(PATIENT_MS).expect("non-zero"),
            route_claim: None,
            ..hylla_settings::shipped_tailscale_lookup().expect("the seed parses")
        };
        let tailnet = tailnet_ips(&lookup);
        assert_eq!(tailnet, vec![ip("100.64.0.9")]);
        let choices = address_choices_with(&lookup, &shipped_order());
        assert_eq!(
            choices.first(),
            Some(&AddressChoice {
                kind: AddressKind::Tailscale,
                ip: ip("100.64.0.9"),
                take: true,
            })
        );
        let mut seen = std::collections::HashSet::new();
        assert!(
            choices
                .iter()
                .all(|c| address_kind(c.ip, &tailnet) == Some(c.kind) && seen.insert(c.ip)),
            "{choices:?}"
        );
        assert!(
            choices
                .windows(2)
                .all(|w| w[0].kind == AddressKind::Tailscale || w[1].kind != AddressKind::Tailscale),
            "{choices:?}"
        );
    }

    #[test]
    fn a_choice_reaches_the_panel_as_kind_and_dotted_ip() {
        let json = serde_json::to_value(AddressChoice {
            kind: AddressKind::Tailscale,
            ip: std::net::Ipv4Addr::new(100, 64, 0, 1),
            take: true,
        })
        .expect("json");
        assert_eq!(
            json,
            serde_json::json!({"kind": "tailscale", "ip": "100.64.0.1", "take": true})
        );
    }

    #[test]
    fn declared_commands_are_added_once() {
        let link = PhoneLink {
            commands: vec!["pty_open".into(), "pty_write".into()],
            ..on("127.0.0.1:4960")
        };
        let listed = commands(&cascade(&link, root()).expect("valid"));
        assert_eq!(
            listed.split(',').filter(|c| *c == "pty_write").count(),
            1,
            "{listed}"
        );
        assert!(listed.ends_with(",pty_open"), "{listed}");
    }

    #[test]
    fn off_declares_no_bind_even_with_an_address_kept() {
        let link = PhoneLink {
            enabled: false,
            ..on("127.0.0.1:4960")
        };
        let cascade = cascade(&link, root()).expect("valid");
        assert!(cascade
            .resolve_optional::<String>(remote::BIND_KEY)
            .expect("readable")
            .is_none());
        assert_eq!(
            remote::declared_expiry_recheck(&cascade).expect("valid"),
            None
        );
    }

    #[test]
    fn every_network_is_refused_at_the_point_of_use_too() {
        assert!(matches!(
            cascade(&on("[::ffff:0.0.0.0]:4960"), root())
                .expect_err("refused")
                .as_slice(),
            [InvalidPhoneLink::ListenUnspecified { .. }]
        ));
    }

    #[test]
    fn the_shipped_bounds_pass_the_servers_own_checks() {
        let cascade = cascade(&on("127.0.0.1:4960"), root()).expect("valid");
        assert_eq!(
            remote::declared_expiry_recheck(&cascade).expect("valid"),
            Some(std::time::Duration::from_secs(60))
        );
        assert_eq!(
            cascade
                .resolve::<String>(remote::BIND_KEY)
                .expect("declared")
                .value,
            "127.0.0.1:4960"
        );
    }
}
