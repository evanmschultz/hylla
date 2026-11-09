//! `hylla-mem-burn` — the synthetic memory workload the mutant watchdog's
//! tests and controls run. It is an instrument, not a tool: `burn` grows
//! memory forever (the runaway), `hold` takes a fixed amount for a fixed time
//! (the bounded control), and `spawn` runs a `burn` child of its own so a
//! test can prove the watchdog counts and kills the whole descendant tree,
//! a `setsid` escapee included.
//!
//! Every mode prints one `hylla-mem-burn:` line naming its pid before it
//! does anything else, so a test can find the pids to check are dead.
//!
//! It serves only the macOS-only watchdog, so elsewhere it refuses loudly.

#[cfg(target_os = "macos")]
fn main() {
    imp::main();
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("hylla-mem-burn: refused: this workload serves the macOS-only memory watchdog");
    std::process::exit(2);
}

#[cfg(target_os = "macos")]
mod imp {
    use std::io::Write;
    use std::time::Duration;

    const MARKER: &str = "hylla-mem-burn:";

    pub(super) fn main() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let code = match args.first().map(String::as_str) {
            Some("burn") => burn(&args[1..]),
            Some("hold") => hold(&args[1..]),
            Some("spawn") => spawn(&args[1..]),
            _ => {
                eprintln!(
                    "usage: hylla-mem-burn burn [--step-mib N] [--step-ms N] [--max-mib N] [--max-secs N] [--setsid] | hold --mib N --secs N | spawn --child-mib N [--setsid-child]"
                );
                2
            }
        };
        std::process::exit(code);
    }

    fn flag(rest: &[String], name: &str) -> Option<u64> {
        rest.iter()
            .position(|a| a == name)
            .and_then(|i| rest.get(i + 1))
            .and_then(|v| v.parse().ok())
    }

    fn has_flag(rest: &[String], name: &str) -> bool {
        rest.iter().any(|a| a == name)
    }

    /// Allocate and touch `--step-mib` MiB (64) every `--step-ms` ms (100), until
    /// something ends this process. Bounded for safety: a burner a test leaked
    /// stops growing at `--max-mib` MiB (4096) and ends itself after
    /// `--max-secs` s (600), so it can never run away unboundedly. A `--setsid`
    /// process leaves its process group on purpose: the watchdog must count and
    /// kill it by pid, not by group.
    fn burn(rest: &[String]) -> i32 {
        if has_flag(rest, "--setsid") {
            // SAFETY: a plain setsid, so the watchdog's walk cannot lean on a
            // process group.
            unsafe { libc::setsid() };
        }
        let step_mib = flag(rest, "--step-mib").unwrap_or(64);
        let step_ms = flag(rest, "--step-ms").unwrap_or(100);
        let max_mib = flag(rest, "--max-mib").unwrap_or(4096);
        let max_secs = flag(rest, "--max-secs").unwrap_or(600);
        println!(
            "{MARKER} pid {} burning {step_mib} MiB every {step_ms} ms",
            std::process::id()
        );
        let _ = std::io::stdout().flush();
        let started = std::time::Instant::now();
        let mut held: Vec<Vec<u8>> = Vec::new();
        loop {
            // `vec![0xA5; n]` writes every page, so the footprint counts it.
            held.push(vec![
                0xA5u8;
                usize::try_from(step_mib * 1024 * 1024).unwrap_or(0)
            ]);
            let grown: u64 = held.iter().map(|v| v.len() as u64).sum();
            if grown / (1024 * 1024) >= max_mib || started.elapsed().as_secs() >= max_secs {
                println!(
                    "{MARKER} pid {} reached its safety bound; holding",
                    std::process::id()
                );
                let _ = std::io::stdout().flush();
                loop {
                    std::thread::sleep(Duration::from_secs(60));
                }
            }
            std::thread::sleep(Duration::from_millis(step_ms));
        }
    }

    /// Hold `--mib` MiB for `--secs` seconds, then exit 0: the real-but-bounded
    /// control that must pass under the cap untouched.
    fn hold(rest: &[String]) -> i32 {
        let mib = flag(rest, "--mib").unwrap_or(0);
        let secs = flag(rest, "--secs").unwrap_or(1);
        // `vec![0xA5; n]` writes every page, so the footprint counts it; the
        // allocation lives to the end of the function, past the sleep.
        let _held = vec![0xA5u8; usize::try_from(mib * 1024 * 1024).unwrap_or(0)];
        println!(
            "{MARKER} pid {} holding {mib} MiB for {secs} s",
            std::process::id()
        );
        let _ = std::io::stdout().flush();
        std::thread::sleep(Duration::from_secs(secs));
        0
    }

    /// Run a `burn` child (with `--setsid` when `--setsid-child` is given) and
    /// wait on it, printing both pids: the tree a watchdog must count whole.
    fn spawn(rest: &[String]) -> i32 {
        let me = std::env::current_exe().unwrap_or_else(|e| {
            eprintln!("{MARKER} cannot resolve myself: {e}");
            std::process::exit(2);
        });
        let step_mib = flag(rest, "--child-mib").unwrap_or(64);
        let step_ms = flag(rest, "--step-ms").unwrap_or(100);
        let mut child_args = vec![
            "burn".to_owned(),
            "--step-mib".to_owned(),
            step_mib.to_string(),
            "--step-ms".to_owned(),
            step_ms.to_string(),
        ];
        if has_flag(rest, "--setsid-child") {
            child_args.push("--setsid".to_owned());
        }
        println!("{MARKER} pid {} spawning a burn child", std::process::id());
        let _ = std::io::stdout().flush();
        let mut child = match std::process::Command::new(me).args(child_args).spawn() {
            Ok(child) => child,
            Err(e) => {
                eprintln!("{MARKER} cannot start the child: {e}");
                return 2;
            }
        };
        println!(
            "{MARKER} parent {} child {}",
            std::process::id(),
            child.id()
        );
        let _ = std::io::stdout().flush();
        let _ = child.wait();
        0
    }
}
