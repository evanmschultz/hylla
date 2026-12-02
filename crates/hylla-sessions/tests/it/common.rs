//! Shared by the test binaries that start the real daemon.

use std::io::{BufRead, BufReader};
use std::process::Child;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

/// A hang guard, not a performance claim: every wait it bounds ends on its own
/// event (a reply, the bytes looked for, an exit), and only a hang lasts this
/// long. It stays under nextest's slow-timeout, so a hang fails with the
/// test's own words.
pub const HANG: Duration = Duration::from_secs(60);

/// The daemon's three client bounds, each at [`HANG`], for a test that is
/// about none of them: the daemon never drops a client because the machine ran
/// the test slowly.
pub fn hang_bounds() -> [String; 6] {
    let ms = HANG.as_millis().to_string();
    [
        "--client-write-timeout-ms".into(),
        ms.clone(),
        "--open-timeout-ms".into(),
        ms.clone(),
        "--input-timeout-ms".into(),
        ms,
    ]
}

/// Reports once a daemon has settled: `true` with its stderr once it says it
/// is serving, `false` once it has exited without saying so. Both are final,
/// so a test judges what the daemon did, never how long a start took under
/// load.
pub fn settle(child: &mut Child) -> mpsc::Receiver<(bool, String)> {
    let stderr = child.stderr.take().expect("piped stderr");
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut seen = String::new();
        let mut lines = BufReader::new(stderr);
        let serving = loop {
            let mut line = String::new();
            match lines.read_line(&mut line) {
                Ok(0) => break false,
                Ok(_) => {
                    seen.push_str(&line);
                    // Printed only after this daemon's own bind succeeded.
                    if line.contains("hylla-sessions: serving") {
                        break true;
                    }
                }
                Err(e) => panic!("reading a daemon's stderr: {e}"),
            }
        };
        // The receiver is dropped only when the test has already failed.
        let _ = tx.send((serving, seen));
    });
    rx
}
