//! One process instance as the kernel knows it, and a signal sent to that
//! instance alone. A pid is only a number: the process it named can exit, be
//! reaped and the number be given to a stranger. A signal through an instance
//! reaches that instance or nobody.
//!
//! The app's test launcher holds the same three pieces; a product crate cannot
//! depend on the app's test helpers, so this crate keeps its own copy. The core
//! daemon's ingest host uses these to end only the language servers it
//! recorded, so it holds no second way to name a process.

/// One process instance: its audit token. Word 5 is the pid and word 7 the
/// instance's version, which a new process on the same pid, or an exec,
/// changes. The kernel compares both before it signals.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Token([u32; 8]);

/// The pid and the version only: they name the instance, and a log line
/// needs nothing more.
impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Token(pid {}, version {})", self.pid(), self.version())
    }
}

impl Token {
    /// The token whose eight words are `words`, as [`Self::words`] gave them. A
    /// token made from words that name no live instance is refused by the kernel
    /// at [`signal`], so it ends nobody.
    #[must_use]
    pub fn from_words(words: [u32; 8]) -> Self {
        Self(words)
    }

    /// The pid the token names.
    #[must_use]
    pub fn pid(&self) -> u32 {
        self.0[5]
    }

    /// The instance's version on that pid.
    #[must_use]
    pub fn version(&self) -> u32 {
        self.0[7]
    }

    /// All eight words, as a handover carries them.
    #[must_use]
    pub fn words(&self) -> [u32; 8] {
        self.0
    }
}

mod kernel {
    #![allow(non_camel_case_types, non_upper_case_globals)]

    use super::Token;

    pub(super) type mach_port_name_t = libc::c_uint;

    /// `task_info` flavor for the audit token, from `mach/task_info.h`.
    pub(super) const TASK_AUDIT_TOKEN: libc::task_flavor_t = 15;
    /// Its size in naturals: `sizeof(audit_token_t) / sizeof(natural_t)`.
    pub(super) const TASK_AUDIT_TOKEN_COUNT: libc::mach_msg_type_number_t = 8;

    unsafe extern "C" {
        /// This task's own port, which `mach_task_self()` reads.
        pub(super) static mach_task_self_: libc::mach_port_t;
        /// From `mach/mach_traps.h`.
        pub(super) fn task_name_for_pid(
            target_tport: mach_port_name_t,
            pid: libc::c_int,
            tn: *mut mach_port_name_t,
        ) -> libc::kern_return_t;
        /// From `mach/mach_port.h`.
        pub(super) fn mach_port_deallocate(
            task: libc::mach_port_t,
            name: mach_port_name_t,
        ) -> libc::kern_return_t;
        /// From `libproc.h`: `sig` to the instance `audittoken` names, or
        /// `ESRCH` when no process is that instance now.
        pub(super) fn proc_signal_with_audittoken(
            audittoken: *mut Token,
            sig: libc::c_int,
        ) -> libc::c_int;
    }
}

/// The token of the process `pid` names now; `None` when it names none this
/// process can see: it is gone, or not ours to see.
#[must_use]
pub fn token_of(pid: u32) -> Option<Token> {
    let raw = libc::c_int::try_from(pid).ok()?;
    let mut name: kernel::mach_port_name_t = 0;
    // SAFETY: `name` is a valid place for the port the call returns, and the
    // task port read is this process's own, set before `main`.
    let got = unsafe { kernel::task_name_for_pid(kernel::mach_task_self_, raw, &mut name) };
    if got != 0 {
        return None;
    }
    let mut token = Token([0; 8]);
    let mut count = kernel::TASK_AUDIT_TOKEN_COUNT;
    // SAFETY: `token` holds the eight naturals `count` says, and `name` is the
    // live name port the call above returned.
    let read = unsafe {
        libc::task_info(
            name,
            kernel::TASK_AUDIT_TOKEN,
            token.0.as_mut_ptr().cast(),
            &mut count,
        )
    };
    // SAFETY: `name` is a right this function holds, released once here.
    unsafe { kernel::mach_port_deallocate(kernel::mach_task_self_, name) };
    (read == 0 && count == kernel::TASK_AUDIT_TOKEN_COUNT && token.pid() == pid).then_some(token)
}

/// Sends `sig` to the instance `token` names: `Ok(true)` once delivered,
/// `Ok(false)` when no process is that instance now (the kernel's `ESRCH`),
/// `Err` for any other refusal.
///
/// # Errors
/// Any refusal of the kernel other than `ESRCH`, such as a process not ours
/// to signal.
pub fn signal(token: &Token, sig: libc::c_int) -> std::io::Result<bool> {
    let mut token = *token;
    // SAFETY: `token` is a whole audit token on this stack, which the call
    // only reads.
    let sent = unsafe { kernel::proc_signal_with_audittoken(&mut token, sig) };
    // Some versions return the error number, others -1 and errno.
    let code = match sent {
        0 => return Ok(true),
        -1 => std::io::Error::last_os_error().raw_os_error().unwrap_or(-1),
        code => code,
    };
    if code == libc::ESRCH {
        Ok(false)
    } else {
        Err(std::io::Error::from_raw_os_error(code))
    }
}

/// The environment the process `pid` names now was started with, as the
/// kernel keeps it: each `NAME=value` entry, in order, as bytes. `None` when
/// the system will not say. Read it between two reads of [`token_of`] to know
/// it belongs to one instance.
///
/// The entries are set when a program starts; no other process can add one to
/// a process that already runs. A process can only write over its own. The
/// kernel can withhold them, as it does for the system's own programs; then
/// the list is empty.
#[must_use]
pub fn environment(pid: u32) -> Option<Vec<Vec<u8>>> {
    environment_in(&procargs(pid)?)
}

/// The environment entries of one `KERN_PROCARGS2` block: argc, the
/// executable's path, padding NULs, argc arguments, then the entries up to the
/// first empty one.
fn environment_in(buf: &[u8]) -> Option<Vec<Vec<u8>>> {
    let (argc, rest) = buf.split_at_checked(std::mem::size_of::<libc::c_int>())?;
    let argc = usize::try_from(libc::c_int::from_ne_bytes(argc.try_into().ok()?)).ok()?;
    let path_end = rest.iter().position(|&b| b == 0)?;
    let rest = &rest[path_end..];
    let start = rest.iter().position(|&b| b != 0)?;
    let mut parts = rest[start..].split(|&b| b == 0);
    for _ in 0..argc {
        parts.next()?;
    }
    Some(
        parts
            .take_while(|part| !part.is_empty())
            .map(<[u8]>::to_vec)
            .collect(),
    )
}

/// When this boot began, in microseconds since the Unix epoch, as the kernel's
/// `kern.boottime` says; `None` when it will not say. A pid and an instance
/// version start again at each boot, so a process named before a reboot is
/// matched only when its recorded boot time is within a minute of this one;
/// see `server_record` in `hylla-core`.
#[must_use]
pub fn boot_time() -> Option<u64> {
    let mut mib = [libc::CTL_KERN, libc::KERN_BOOTTIME];
    let mut at = libc::timeval {
        tv_sec: 0,
        tv_usec: 0,
    };
    let mut len = std::mem::size_of::<libc::timeval>();
    // SAFETY: both pointers are to live locals of the sizes given.
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            2,
            (&raw mut at).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 || len != std::mem::size_of::<libc::timeval>() {
        return None;
    }
    let secs = u64::try_from(at.tv_sec).ok()?;
    let micros = u64::try_from(at.tv_usec).ok()?;
    secs.checked_mul(1_000_000)?.checked_add(micros)
}

/// The kernel's `KERN_PROCARGS2` bytes of the process `pid` names now: argc,
/// the executable's path, padding NULs, the arguments and the environment.
/// `None` when the system will not say.
pub(crate) fn procargs(pid: u32) -> Option<Vec<u8>> {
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
    buf.truncate(size);
    Some(buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Child, Command};
    use std::time::{Duration, Instant};

    /// Children this test owns, killed and reaped on every path. They are
    /// unreaped until then, so their pids cannot name anyone else.
    struct Owned(Vec<Child>);

    impl Drop for Owned {
        fn drop(&mut self) {
            for child in &mut self.0 {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    fn sleeper() -> Child {
        Command::new("/bin/sleep").arg("30").spawn().unwrap()
    }

    /// The child's token once its exec has landed: an exec changes the
    /// version, so a token read before it names an instance already gone.
    fn settled_token(child: &Child) -> Token {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let token = token_of(child.id()).expect("a token for an owned child");
            if crate::process::name(child.id()).as_deref() == Some("sleep") {
                // Read again after the name, so the token is the exec'd one.
                let after = token_of(child.id()).expect("a token for an owned child");
                if after == token {
                    return token;
                }
            }
            assert!(Instant::now() < deadline, "the child never ran sleep");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn running(child: &mut Child) -> bool {
        child.try_wait().unwrap().is_none()
    }

    /// The signal a child ended by, within a bounded wait.
    fn ended_by(child: &mut Child) -> Option<i32> {
        use std::os::unix::process::ExitStatusExt;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                return status.signal();
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The boot time reads, is the same twice, and lies before now. Catches: a
    /// read of the wrong size or units, which would make every record of this
    /// boot look stale.
    #[test]
    fn the_boot_time_reads_and_holds() {
        let boot = boot_time().expect("the kernel names its boot time");
        assert_eq!(boot_time(), Some(boot));
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("a clock after the epoch")
            .as_micros();
        assert!(u128::from(boot) < now, "{boot} is not before {now}");
    }

    mod real_program {
        use super::*;

        /// A token with its version bumped, and one carrying the sibling's pid,
        /// are refused as gone and end nobody; then the true token ends its own
        /// child alone. The refused rows run before any true token is used, and
        /// nothing is sent once the child is reaped. Catches: a token read from the
        /// wrong words, a refusal read as delivered, or a signal that reaches a
        /// process by its number rather than its instance.
        #[test]
        fn a_token_ends_its_own_instance_and_a_wrong_one_ends_nobody() {
            // Owned before the next is started, so a failed start ends the first.
            let mut kids = Owned(Vec::new());
            for _ in 0..2 {
                kids.0.push(sleeper());
            }
            let target = settled_token(&kids.0[0]);
            let sibling = kids.0[1].id();
            assert_eq!(target.pid(), kids.0[0].id());

            let mut bumped = target;
            bumped.0[7] = bumped.0[7].wrapping_add(1);
            let mut crossed = target;
            crossed.0[5] = sibling;
            for (row, wrong) in [("bumped version", bumped), ("sibling's pid", crossed)] {
                assert!(
                    !signal(&wrong, libc::SIGKILL).unwrap(),
                    "{row} was delivered"
                );
            }
            // Signals are delivered before the call returns; a short wait lets a
            // wrongly delivered one finish ending its process.
            std::thread::sleep(Duration::from_millis(50));
            assert!(running(&mut kids.0[0]), "a refused token ended its pid");
            assert!(running(&mut kids.0[1]), "a refused token ended the sibling");

            assert!(
                signal(&target, libc::SIGKILL).unwrap(),
                "the true token was refused"
            );
            assert_eq!(ended_by(&mut kids.0[0]), Some(libc::SIGKILL));
            assert!(running(&mut kids.0[1]), "the true token ended the sibling");
            // No token is sent after the reap: the pid is no longer this test's.
        }

        /// A child started with one more variable shows it in the environment the
        /// kernel keeps, after its arguments, and a block whose arguments hold the
        /// same words is not read as one. The child is this test program, run again:
        /// the kernel withholds the environment of the system's own programs.
        /// Catches: arguments read as the environment, or an entry cut short.
        #[test]
        fn the_environment_a_child_was_started_with_reads_after_its_arguments() {
            use std::process::Stdio;
            const MARK: &str = "HYLLA_TEST_INSTANCE_MARK";
            if std::env::var_os(MARK).is_some() {
                // The child: it waits on its input, which the parent holds until the drop ends it.
                let _ = std::io::Read::read(&mut std::io::stdin(), &mut [0u8; 1]);
                return;
            }
            let mut kids = Owned(Vec::new());
            kids.0.push(
            Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "instance::tests::real_program::the_environment_a_child_was_started_with_reads_after_its_arguments",
                    "HYLLA_TEST_INSTANCE_MARK=in-an-argument",
                ])
                .env(MARK, "in-the-environment")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
            let entries = environment(kids.0[0].id()).expect("an owned child's environment");
            let marks: Vec<&[u8]> = entries
                .iter()
                .map(Vec::as_slice)
                .filter(|entry| entry.starts_with(b"HYLLA_TEST_INSTANCE_MARK="))
                .collect();
            assert_eq!(
                marks,
                vec![&b"HYLLA_TEST_INSTANCE_MARK=in-the-environment"[..]]
            );

            let mut block = 2i32.to_ne_bytes().to_vec();
            block.extend_from_slice(b"/bin/x\0\0\0/bin/x\0A=1\0B=2\0\0apple=1\0");
            assert_eq!(
                environment_in(&block),
                Some(vec![b"B=2".to_vec()]),
                "the second argument was read as an entry, or the apple strings were"
            );
        }
    }

    /// A pid with no process has no token. Catches: a token made up from a
    /// failed read, which a caller would then signal.
    #[test]
    fn a_missing_pid_has_no_token() {
        // pid_t is 32-bit and no system hands out its largest value.
        assert_eq!(token_of(i32::MAX as u32), None);
    }
}
