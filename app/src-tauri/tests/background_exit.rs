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
