//! A background launch that ends says how it ended, and launches that start
//! together do not end one another. The app is launchd's child, so its exit
//! status never reaches the test; what launchd recorded (a signal and who sent
//! it, or a reason such as a Gatekeeper block) is the only account of a death
//! that wrote nothing to stderr.

#![cfg(target_os = "macos")]

mod background;

use std::path::Path;
use std::time::{Duration, Instant};

#[test]
fn a_killed_launch_reports_the_signal_and_who_sent_it() {
    let data = tempfile::tempdir().expect("a temp data root");
    let path = |p: &Path| p.to_str().expect("a utf-8 temp dir").to_owned();
    let mut app = background::launch(
        Path::new(env!("CARGO_BIN_EXE_hylla-app")),
        &[("HYLLA_DATA_DIR", path(data.path()))],
        None,
    );
    let pid = app.pid.expect("the launch found its app");
    // Killed once it runs its own code, as the gate's apps were when they
    // died; its claim on the data dir is among the first things it does.
    let deadline = Instant::now() + Duration::from_secs(60);
    while !data.path().join("app.lock").exists() {
        assert!(app.alive(), "the app ended early: {}", app.exit_report());
        assert!(
            Instant::now() < deadline,
            "the app claimed no data dir in 60s"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    let pid_t = libc::pid_t::try_from(pid).expect("a pid fits pid_t");
    // SAFETY: kill(2) takes plain integers and touches no memory of ours.
    let sent = unsafe { libc::kill(pid_t, libc::SIGTERM) };
    assert_eq!(
        sent,
        0,
        "kill -TERM {pid}: {}",
        std::io::Error::last_os_error()
    );
    let deadline = Instant::now() + Duration::from_secs(30);
    while app.alive() {
        assert!(Instant::now() < deadline, "{pid} outlived SIGTERM by 30s");
        std::thread::sleep(Duration::from_millis(100));
    }
    let report = app.exit_report();
    assert!(
        report.contains("SIGTERM") && report.contains("sent by"),
        "the report does not say how the app ended:\n{report}"
    );
}

/// A run killed mid-test (nextest's slow-timeout terminate) leaves its app
/// running under the test's stable id, and the next run of that test must not
/// refuse for it: the leftover is ended and the launch goes ahead.
#[test]
fn a_leftover_of_a_killed_run_is_ended_and_the_next_launch_starts() {
    let bin = Path::new(env!("CARGO_BIN_EXE_hylla-app"));
    let first_data = tempfile::tempdir().expect("a temp data root");
    let path = |p: &Path| p.to_str().expect("a utf-8 temp dir").to_owned();
    let first = background::launch(bin, &[("HYLLA_DATA_DIR", path(first_data.path()))], None);
    let id = first
        .bundle_id()
        .expect("a background launch has an id")
        .to_owned();
    let old = first.pid.expect("the launch found its app");
    // The killed run: nothing of it is dropped, so its app keeps running.
    first.abandon();
    assert!(alive(old), "the first app {old} ended by itself");

    let data = tempfile::tempdir().expect("a temp data root");
    let second = background::launch_as(bin, &[("HYLLA_DATA_DIR", path(data.path()))], None, &id);
    let new = second.pid.expect("the second launch found its app");
    assert_ne!(
        new, old,
        "the second launch found the leftover, not its own app"
    );
    assert!(!alive(old), "the leftover {old} still runs");
}

/// Two lanes run the same test at once, each from its own build dir: one app,
/// one wrapper, so the second launch waits for the first to end instead of
/// refusing for it or ending it.
#[test]
fn the_same_test_from_two_build_dirs_takes_turns() {
    let bin = Path::new(env!("CARGO_BIN_EXE_hylla-app"));
    // A second build dir on the binary's own volume, where the copy clones.
    let other = tempfile::Builder::new()
        .prefix("other-build-dir")
        .tempdir_in(bin.parent().expect("the binary's dir"))
        .expect("a second build dir");
    let other_bin = other.path().join("hylla-app");
    std::fs::copy(bin, &other_bin).expect("the binary in the second build dir");
    let path = |p: &Path| p.to_str().expect("a utf-8 temp dir").to_owned();
    // What `launch` gives this test in either build dir: nothing of the dir
    // enters it.
    let id = background::site("hylla-app::background_exit", "take-turns", 0).id;

    let first_data = tempfile::tempdir().expect("a temp data root");
    let mut first = background::launch_as(
        bin,
        &[("HYLLA_DATA_DIR", path(first_data.path()))],
        None,
        &id,
    );
    let old = first.pid.expect("the first launch found its app");
    let second_id = id.clone();
    let second = std::thread::spawn(move || {
        let data = tempfile::tempdir().expect("a temp data root");
        let started = Instant::now();
        let app = background::launch_as(
            &other_bin,
            &[("HYLLA_DATA_DIR", path(data.path()))],
            None,
            &second_id,
        );
        (started.elapsed(), app, data)
    });
    std::thread::sleep(Duration::from_secs(4));
    assert!(
        first.alive(),
        "the second launch ended the first, which still ran: {}",
        first.exit_report()
    );
    assert!(
        !second.is_finished(),
        "the second launch did not wait for the first"
    );
    drop(first);
    let (waited, mut app, _data) = second
        .join()
        .unwrap_or_else(|_| panic!("the second launch failed; its panic is above"));
    assert!(
        waited >= Duration::from_secs(4),
        "it waited only {waited:?}"
    );
    assert!(app.alive(), "the second app is not running");
    assert_ne!(
        app.pid,
        Some(old),
        "the second launch found the first's app"
    );
}

fn alive(pid: u32) -> bool {
    let pid = libc::pid_t::try_from(pid).expect("a pid fits pid_t");
    // SAFETY: kill(2) with signal 0 only checks the pid; it touches no memory.
    unsafe { libc::kill(pid, 0) == 0 }
}

/// The real-app tier's shape: nine suites launch the app at once and some
/// finish early, removing their wrappers while the rest still wait to be
/// assessed. macOS assesses each new bundle by the name the kernel gives its
/// executable; while wrappers shared one file, that name could be a sibling's
/// wrapper, and its removal got the waiting launch killed ("Gatekeeper policy
/// blocked execution") before it ran a line of its own.
#[test]
fn launches_that_start_together_outlive_siblings_that_end_early() {
    const LAUNCHES: usize = 9;
    let bin = Path::new(env!("CARGO_BIN_EXE_hylla-app"));
    let started = Instant::now();
    let launches: Vec<_> = (0..LAUNCHES)
        .map(|i| {
            std::thread::spawn(move || {
                let data = tempfile::tempdir().expect("a temp data root");
                let dir = data.path().to_str().expect("a utf-8 temp dir").to_owned();
                let mut app = background::launch(bin, &[("HYLLA_DATA_DIR", dir)], None);
                if i % 2 == 1 {
                    // Ends while its siblings still wait to be assessed.
                    std::thread::sleep(Duration::from_millis(1500));
                    return None;
                }
                // Longer than the assessments of all nine take, under load.
                let deadline = Instant::now() + Duration::from_secs(30);
                while Instant::now() < deadline {
                    if !app.alive() {
                        return Some(format!(
                            "launch {i}, {:?} after the first started: {}",
                            started.elapsed(),
                            app.exit_report()
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(250));
                }
                None
            })
        })
        .collect();
    let deaths: Vec<String> = launches
        .into_iter()
        .filter_map(|launch| launch.join().expect("a launch thread"))
        .collect();
    assert!(
        deaths.is_empty(),
        "{} of {} launches that should have lived died:\n{}",
        deaths.len(),
        LAUNCHES.div_ceil(2),
        deaths.join("\n----\n")
    );
}
