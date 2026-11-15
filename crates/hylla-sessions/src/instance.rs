//! One process instance as the kernel knows it, and a signal sent to that
//! instance alone. A pid is only a number: the process it named can exit, be
//! reaped and the number be given to a stranger. A signal through an instance
//! reaches that instance or nobody.
//!
//! The app's test launcher holds the same three pieces; a product crate cannot
//! depend on the app's test helpers, so this crate keeps its own copy.

/// One process instance: its audit token. Word 5 is the pid and word 7 the
/// instance's version, which a new process on the same pid, or an exec,
/// changes. The kernel compares both before it signals.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Token([u32; 8]);

/// The pid and the version only: they name the instance, and a log line
/// needs nothing more.
impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Token(pid {}, version {})", self.pid(), self.version())
    }
}

impl Token {
    /// The pid the token names.
    pub(crate) fn pid(&self) -> u32 {
        self.0[5]
    }

    /// The instance's version on that pid.
    pub(crate) fn version(&self) -> u32 {
        self.0[7]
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
pub(crate) fn token_of(pid: u32) -> Option<Token> {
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
pub(crate) fn signal(token: &Token, sig: libc::c_int) -> std::io::Result<bool> {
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

    /// A token with its version bumped, and one carrying the sibling's pid,
    /// are refused as gone and end nobody; then the true token ends its own
    /// child alone, and is refused once that child is reaped. The refused
    /// rows run before any true token is used. Catches: a token read from the
    /// wrong words, a refusal read as delivered, or a signal that reaches a
    /// process by its number rather than its instance.
    #[test]
    fn a_token_ends_its_own_instance_and_a_wrong_one_ends_nobody() {
        let mut kids = Owned(vec![sleeper(), sleeper()]);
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
        // The kernel's refusal of a reaped instance. Its pid may name a
        // stranger by now, but the bumped row above showed the kernel
        // compares the version first, and a new process has a new one.
        assert!(
            !signal(&target, libc::SIGKILL).unwrap(),
            "a reaped instance's token was delivered"
        );
    }

    /// A pid with no process has no token. Catches: a token made up from a
    /// failed read, which a caller would then signal.
    #[test]
    fn a_missing_pid_has_no_token() {
        // pid_t is 32-bit and no system hands out its largest value.
        assert_eq!(token_of(i32::MAX as u32), None);
    }
}
