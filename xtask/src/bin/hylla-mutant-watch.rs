//! `hylla-mutant-watch` — the memory watchdog around a mutation run's test
//! invocations (`xtask/src/mutant_watch.rs` holds the behaviour).
//!
//! Three forms:
//!
//! - `hylla-mutant-watch run -- <argv...>`: wrap one command and its whole
//!   descendant tree. Exits 90 (`EXIT_CAP`) when the tree crossed the cap,
//!   3 (`EXIT_REFUSED`) when the watchdog refused or a reading failed, and
//!   the command's own exit code otherwise.
//! - as `$CARGO` during a mutation run: cargo-mutants invokes it for every
//!   cargo phase. A test phase (`cargo test`, `cargo nextest run`, both
//!   without `--no-run`) is watched; every other phase is exec'd straight
//!   through. After a cap kill the watchdog STAYS ALIVE until
//!   cargo-mutants' own test timeout ends the phase, so the outcome is
//!   `Timeout` — never `CaughtMutant`, never a pass.
//! - `hylla-mutant-watch sentinel --parent <pid> --root <pid>`: the
//!   fail-closed sentinel a watch spawns; it kills the watched tree if the
//!   watchdog that spawned it dies.
//!
//! The footprint and pid-walk syscalls exist only on macOS. Elsewhere the
//! binary refuses loudly: an unwatched mutation run must never look watched.

#[cfg(target_os = "macos")]
fn main() {
    imp::main();
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!(
        "hylla-mutant-watch: refused: the memory watchdog runs only on macOS; nothing was started"
    );
    std::process::exit(3);
}

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::OsStr;
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command};
    use std::time::Duration;

    use xtask::mutant_watch::{
        EXIT_CAP, EXIT_REFUSED, MARKER, RealReader, Watched, cap_bytes, guards_file_for_this_run,
        run_sentinel, signal_target, spawn_sentinel, watch,
    };

    pub(super) fn main() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        std::process::exit(dispatch(&args));
    }

    fn dispatch(args: &[String]) -> i32 {
        let words: Vec<&str> = args.iter().map(String::as_str).collect();
        match words.as_slice() {
            ["sentinel", rest @ ..] => match parse_sentinel(rest) {
                Some((parent, root)) => {
                    run_sentinel(parent, root);
                    0
                }
                None => {
                    eprintln!(
                        "{MARKER} usage: sentinel --parent <pid> --root <pid> (each a process id from 2 to 2147483647)"
                    );
                    EXIT_REFUSED
                }
            },
            ["run", "--", argv @ ..] => {
                let Some((program, run_args)) = argv.split_first() else {
                    eprintln!("{MARKER} nothing to run after `--`");
                    return EXIT_REFUSED;
                };
                watched(program, run_args, Hold::None)
            }
            // Everything else is a cargo invocation the mutation runner made.
            _ => proxy(args),
        }
    }

    /// Both pids must be valid signal targets, so a bad one is refused here
    /// with nothing started or signalled.
    fn parse_sentinel(args: &[&str]) -> Option<(u32, u32)> {
        let mut parent = None;
        let mut root = None;
        let mut rest = args;
        while let [name, value, tail @ ..] = rest {
            let pid = value
                .parse::<u32>()
                .ok()
                .filter(|&pid| signal_target(pid).is_some());
            match *name {
                "--parent" => parent = pid,
                "--root" => root = pid,
                _ => return None,
            }
            rest = tail;
        }
        if !rest.is_empty() {
            return None;
        }
        Some((parent?, root?))
    }

    /// Whether the watched run, once stopped, holds until the mutation
    /// runner's own timeout ends the phase.
    enum Hold {
        None,
        UntilRunnerTimeout,
    }

    fn watched<S: AsRef<OsStr>>(program: &str, args: &[S], hold: Hold) -> i32 {
        // The cap is read before the child starts, so a broken cap file
        // refuses with nothing started.
        let cap = match cap_bytes(guards_file_for_this_run().as_deref()) {
            Ok(cap) => cap,
            Err(problem) => {
                eprintln!("{MARKER} refused: {problem}");
                return EXIT_REFUSED;
            }
        };
        let mut child = match Command::new(program).args(args).spawn() {
            Ok(child) => child,
            Err(e) => {
                eprintln!("{MARKER} refused: cannot start `{program}`: {e}");
                return EXIT_REFUSED;
            }
        };
        // Fail closed: a watch without its sentinel cannot contain a dead
        // watchdog, so it refuses rather than watch less than wholly.
        let mut sentinel = match spawn_sentinel(child.id()) {
            Ok(sentinel) => Some(sentinel),
            Err(why) => {
                eprintln!("{MARKER} refused: {why}");
                kill_child_and_sentinel(&mut child, &mut None);
                return EXIT_REFUSED;
            }
        };
        let mut reader = RealReader;
        let outcome = watch(&mut child, &mut reader, cap);
        kill_child_and_sentinel(&mut child, &mut sentinel);
        match (outcome, hold) {
            (Watched::Child(code), _) => code,
            // A failed reading is a refusal, never a cap kill: the tree was
            // not measured over the cap, so the cap code would misname it.
            (Watched::Reader(_), Hold::None) => EXIT_REFUSED,
            // Under a mutation run any stop holds: a plain non-zero exit
            // would read as the tests catching the mutant.
            (Watched::Cap(_) | Watched::Reader(_), hold) => hold_exit(hold),
        }
    }

    /// After a stopped run there is no honest exit code left: a zero reads as
    /// the tests passing, a plain non-zero as the tests catching a mutant.
    /// Hold until the mutation runner's own timeout ends the phase instead.
    /// Outside a mutation run no timeout is coming, so the hold is bounded and
    /// ends by killing this process — still no exit code a pass could read.
    fn hold_exit(hold: Hold) -> ! {
        match hold {
            Hold::None => std::process::exit(EXIT_CAP),
            Hold::UntilRunnerTimeout => {
                eprintln!(
                    "{MARKER} holding the phase open so the mutation runner's own timeout ends it: its outcome is a timeout, never caught and never a pass"
                );
                let bound = Duration::from_secs(2 * 60 * 60);
                let started = std::time::Instant::now();
                while started.elapsed() < bound {
                    std::thread::sleep(Duration::from_secs(1));
                }
                eprintln!(
                    "{MARKER} no mutation-runner timeout arrived within the hold bound; killing this run rather than exiting with a code a pass could read"
                );
                // SAFETY: a plain self-directed kill.
                unsafe { libc::kill(libc::getpid(), libc::SIGKILL) };
                unreachable!("SIGKILL does not return");
            }
        }
    }

    fn proxy(args: &[String]) -> i32 {
        if is_test_phase(args) {
            return watched("cargo", args, Hold::UntilRunnerTimeout);
        }
        // `exec` returns only when it failed to replace this process.
        let e = Command::new("cargo").args(args).exec();
        eprintln!("{MARKER} refused: cannot exec cargo: {e}");
        EXIT_REFUSED
    }

    /// The two test-phase shapes cargo-mutants runs: `cargo test ...` and
    /// `cargo nextest run ...`, both without `--no-run` (that one builds the
    /// tests without running them — a build phase, never watched).
    fn is_test_phase(args: &[String]) -> bool {
        match args.first().map(String::as_str) {
            Some("test") => !args.iter().any(|a| a == "--no-run"),
            Some("nextest") => {
                args.get(1).map(String::as_str) == Some("run")
                    && !args.iter().any(|a| a == "--no-run")
            }
            _ => false,
        }
    }

    fn kill_child_and_sentinel(child: &mut Child, sentinel: &mut Option<Child>) {
        // Best effort: the child may already have exited and been reaped.
        let _ = child.kill();
        let _ = child.wait();
        if let Some(sentinel) = sentinel {
            let _ = sentinel.kill();
            let _ = sentinel.wait();
        }
    }

    #[cfg(test)]
    mod tests {
        use super::parse_sentinel;

        #[test]
        fn parse_sentinel_refuses_a_pid_that_is_no_signal_target() {
            for bad in ["0", "1", "2147483648", "4294967295", "-1", "abc", ""] {
                assert_eq!(
                    parse_sentinel(&["--parent", bad, "--root", "4242"]),
                    None,
                    "--parent {bad:?} is refused"
                );
                assert_eq!(
                    parse_sentinel(&["--parent", "4242", "--root", bad]),
                    None,
                    "--root {bad:?} is refused"
                );
            }
            assert_eq!(
                parse_sentinel(&["--parent", "2", "--root", "2147483647"]),
                Some((2, 2147483647))
            );
        }
    }
}
