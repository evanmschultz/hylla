//! Two daemons racing to take over a stale socket.
//!
//! Its own test binary: a daemon another test spawns while this test's
//! listener is open inherits that listener, and the stale socket answers.

#![cfg(unix)]

#[path = "it/common.rs"]
mod common;

use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Instant;

use common::{HANG, hang_bounds, left};
use hylla_test_support::daemon_fixture::Program;

const BIN: &str = env!("CARGO_BIN_EXE_hylla-sessions");

fn socket_dir() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("hs")
        .tempdir()
        .expect("tempdir")
}

mod real_program {
    use super::*;

    /// Two daemons launched together on a socket a dead daemon left: exactly one
    /// may serve, or sessions split across a daemon nobody can reach.
    #[test]
    fn two_daemons_racing_for_a_stale_socket_leave_exactly_one_serving() {
        let dir = socket_dir();
        let program = Program::new(Path::new(BIN));
        for round in 0..20 {
            let socket = dir.path().join(format!("r{round}.sock"));
            drop(UnixListener::bind(&socket).expect("leave a stale socket"));
            // A round proves nothing unless no process still listens there.
            let probe = UnixStream::connect(&socket);
            assert!(
                matches!(&probe, Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused),
                "round {round}: stale socket still answers: {probe:?}"
            );
            drop(probe);
            let spawn = || {
                Command::new(program.path())
                    .args(["serve", "--socket"])
                    .arg(&socket)
                    .args(hang_bounds())
                    .stdin(Stdio::null())
                    .stderr(Stdio::piped())
                    .spawn()
                    .expect("spawn")
            };
            let mut racers = [spawn(), spawn()];
            let settled = racers.each_mut().map(common::settle);
            // Only a real hang reaches this deadline: every daemon serves or exits.
            let deadline = Instant::now() + HANG;
            let served: Vec<_> = settled
                .iter()
                .map(|rx| rx.recv_timeout(left(deadline)))
                .collect();
            // Before any assertion, so a failed round leaves no daemon running.
            for mut c in racers {
                if c.try_wait().expect("try_wait").is_none() {
                    c.kill().expect("kill");
                }
                c.wait().expect("reap");
            }
            let served: Vec<(bool, String)> = served
                .into_iter()
                .map(|r| r.unwrap_or_else(|e| panic!("round {round}: a daemon never settled: {e}")))
                .collect();
            let bound = served.iter().filter(|(serving, _)| *serving).count();
            assert_eq!(bound, 1, "round {round}: {bound} daemons bound: {served:?}");
        }
    }
}
