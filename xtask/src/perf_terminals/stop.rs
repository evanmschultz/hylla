//! SIGTERM and SIGINT stop a run between its steps instead of ending the process, so the run
//! still ends what it started and writes what it measured. The handler only records the signal;
//! the run checks for it wherever it waits.

use std::ffi::c_int;
use std::sync::atomic::{AtomicI32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};

pub const SIGINT: c_int = 2;
pub const SIGTERM: c_int = 15;

/// The process-wide record the handler writes: 0, or the last signal caught.
static CAUGHT: AtomicI32 = AtomicI32::new(0);

// `signal` is part of libSystem (libc elsewhere), which every binary links.
unsafe extern "C" {
    fn signal(sig: c_int, handler: extern "C" fn(c_int)) -> usize;
}

/// `SIG_ERR`, the all-ones handler value `signal` returns when it fails.
const SIG_ERR: usize = usize::MAX;

extern "C" fn record(sig: c_int) {
    // An atomic store is async-signal-safe; nothing else runs here.
    CAUGHT.store(sig, Ordering::SeqCst);
}

pub fn name(sig: i32) -> String {
    match sig {
        SIGINT => "SIGINT".into(),
        SIGTERM => "SIGTERM".into(),
        other => format!("signal {other}"),
    }
}

/// Where a run reads whether it was told to stop.
#[derive(Clone, Copy)]
pub struct Stop(&'static AtomicI32);

impl Stop {
    /// Routes SIGTERM and SIGINT to this process's record; refuses loudly if the OS will not.
    pub fn install() -> Result<Self> {
        for sig in [SIGINT, SIGTERM] {
            // SAFETY: `record` is an `extern "C" fn(c_int)` that only stores to an atomic.
            if unsafe { signal(sig, record) } == SIG_ERR {
                bail!(
                    "routing {} to the run failed ({}): a stopped run could not clean up, so it \
                     does not start",
                    name(sig),
                    std::io::Error::last_os_error()
                );
            }
        }
        Ok(Stop(&CAUGHT))
    }

    /// A record of its own, so a test's stop never reaches another test.
    #[cfg(test)]
    pub fn private() -> Self {
        Stop(Box::leak(Box::new(AtomicI32::new(0))))
    }

    #[cfg(test)]
    pub fn raise(&self, sig: c_int) {
        self.0.store(sig, Ordering::SeqCst);
    }

    /// The signal that stopped the run, by name.
    pub fn caught(&self) -> Option<String> {
        match self.0.load(Ordering::SeqCst) {
            0 => None,
            sig => Some(name(sig)),
        }
    }

    pub fn check(&self) -> Result<()> {
        match self.caught() {
            Some(sig) => bail!("stopped by {sig}"),
            None => Ok(()),
        }
    }

    /// Sleeps for `d`, ending early with an error once a signal is caught.
    pub fn sleep(&self, d: Duration) -> Result<()> {
        let end = Instant::now() + d;
        loop {
            self.check()?;
            let now = Instant::now();
            if now >= end {
                return Ok(());
            }
            thread::sleep((end - now).min(Duration::from_millis(100)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" {
        fn raise(sig: c_int) -> c_int;
    }

    /// A child owns the real handlers so sibling tests keep their process-wide signal state.
    #[test]
    fn a_real_signal_is_recorded_not_fatal() {
        const CHILD_ENV: &str = "HYLLA_PERF_TERMINALS_SIGNAL_TEST_CHILD";
        const CHILD_OK: &str = "real signal assertions passed";
        if std::env::var_os(CHILD_ENV).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "perf_terminals::stop::tests::a_real_signal_is_recorded_not_fatal",
                    "--exact",
                    "--nocapture",
                ])
                .env(CHILD_ENV, "1")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                output.status.success(),
                "signal child exited {}\nstdout: {stdout}\nstderr: {stderr}",
                output.status
            );
            assert!(
                stdout.lines().any(|line| line.ends_with(CHILD_OK)),
                "signal child did not finish its assertions\nstdout: {stdout}\nstderr: {stderr}"
            );
            return;
        }
        let stop = Stop::install().unwrap();
        assert_eq!(stop.caught(), None);
        // SAFETY: the handler for SIGTERM is installed above; raise takes a plain signal number.
        assert_eq!(unsafe { raise(SIGTERM) }, 0);
        assert_eq!(stop.caught().as_deref(), Some("SIGTERM"));
        // SAFETY: as above, for SIGINT.
        assert_eq!(unsafe { raise(SIGINT) }, 0);
        assert_eq!(stop.caught().as_deref(), Some("SIGINT"));
        let err = format!("{:#}", stop.check().unwrap_err());
        assert_eq!(err, "stopped by SIGINT");
        println!("{CHILD_OK}");
    }

    #[test]
    fn a_stop_ends_a_sleep_early_and_none_lets_it_run() {
        let stop = Stop::private();
        let t0 = Instant::now();
        stop.sleep(Duration::from_millis(250)).unwrap();
        assert!(t0.elapsed() >= Duration::from_millis(250));
        let s2 = stop;
        let t = thread::spawn(move || {
            thread::sleep(Duration::from_millis(200));
            s2.raise(SIGTERM);
        });
        let t0 = Instant::now();
        let err = stop.sleep(Duration::from_secs(30)).unwrap_err();
        t.join().unwrap();
        assert!(t0.elapsed() < Duration::from_secs(5));
        assert_eq!(format!("{err}"), "stopped by SIGTERM");
        assert_eq!(name(9), "signal 9");
    }
}
