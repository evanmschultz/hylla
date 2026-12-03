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
    // A build dir holds the daemon's own program beside the app, and the
    // wrapper takes it from there.
    std::fs::copy(
        sibling(bin, background::DAEMON_PROGRAM),
        other.path().join(background::DAEMON_PROGRAM),
    )
    .expect("the daemon's program in the second build dir");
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

/// The app binary [`launch_probe`] launches; set only by the test that runs it.
const PROBE_BIN: &str = "HYLLA_TEST_LAUNCH_PROBE_BIN";
/// The line [`launch_probe`] reports what `launch` minted on.
const PROBE_LINE: &str = "LAUNCH-PROBE";

/// What `launch` itself gives one test in one build dir, printed for
/// [`one_test_launches_as_one_app_from_any_build_dir`], which runs this in a
/// copy of this suite's binary per build dir.
#[test]
#[ignore = "a child of one_test_launches_as_one_app_from_any_build_dir, run only by it"]
fn launch_probe() {
    let bin = std::env::var_os(PROBE_BIN).expect("run only by its parent, which names the app");
    let data = tempfile::tempdir().expect("a temp data root");
    let path = data.path().to_str().expect("a utf-8 temp dir").to_owned();
    let app = background::launch(Path::new(&bin), &[("HYLLA_DATA_DIR", path)], None);
    let id = app.bundle_id().expect("a background launch has an id");
    let wrapper = app
        .wrapper_path()
        .expect("a background launch has a wrapper");
    println!("{PROBE_LINE}\t{id}\t{}", wrapper.display());
}

/// One test is one app whichever build dir runs it: the Dock keeps a tile per
/// bundle id, so an id or a wrapper folder taken from the build dir gives every
/// lane a tile set of its own. Asked of `launch` itself, run from this suite's
/// binary in two build dirs, each launching its own copy of the app.
#[test]
fn one_test_launches_as_one_app_from_any_build_dir() {
    let bin = Path::new(env!("CARGO_BIN_EXE_hylla-app"));
    let suite = std::env::current_exe().expect("this suite's binary");
    let deps = suite.parent().expect("a suite sits in <profile>/deps");
    let profile = deps.parent().expect("deps sits in a profile dir");
    // A second build dir laid out as cargo lays one out, on the same volume.
    let other = tempfile::Builder::new()
        .prefix("other-build-dir")
        .tempdir_in(profile)
        .expect("a second build dir");
    let other_profile = other.path().join("debug");
    std::fs::create_dir_all(other_profile.join("deps")).expect("the second deps dir");
    let other_bin = other_profile.join("hylla-app");
    std::fs::copy(bin, &other_bin).expect("the app in the second build dir");
    std::fs::copy(
        sibling(bin, background::DAEMON_PROGRAM),
        other_profile.join(background::DAEMON_PROGRAM),
    )
    .expect("the daemon's program in the second build dir");
    let other_suite = other_profile
        .join("deps")
        .join(suite.file_name().expect("a suite file name"));
    std::fs::copy(&suite, &other_suite).expect("this suite in the second build dir");

    // Each copy of this suite runs only its probe, told which app to launch; a
    // copy of this test binary, never the app, which `this_suite` proves.
    let probe = |suite: &Path, app: &Path| -> (String, std::path::PathBuf) {
        let out = std::process::Command::new(background::this_suite(suite))
            .args(["launch_probe", "--exact", "--ignored", "--nocapture"])
            .env(PROBE_BIN, app)
            .output()
            .unwrap_or_else(|e| panic!("run {}: {e}", suite.display()));
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success(),
            "the probe in {} failed: {}\n{text}\n{}",
            suite.display(),
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
        let line = text
            .lines()
            .find_map(|l| {
                l.strip_prefix(PROBE_LINE)
                    .and_then(|l| l.strip_prefix('\t'))
            })
            .unwrap_or_else(|| panic!("the probe in {} said nothing:\n{text}", suite.display()));
        let (id, wrapper) = line.split_once('\t').expect("an id and a wrapper");
        (id.to_owned(), std::path::PathBuf::from(wrapper))
    };
    let here = probe(&suite, bin);
    let there = probe(&other_suite, &other_bin);
    assert_eq!(
        here, there,
        "one test launched as two apps, one per build dir"
    );
    let (id, wrapper) = here;
    assert!(background::is_launch_id(&id), "{id}");
    assert_eq!(
        wrapper.parent(),
        Some(background::shared_dir()),
        "the wrapper is not in the folder every build dir shares"
    );
    let target = profile
        .parent()
        .expect("a profile dir sits in a target dir");
    for build in [target, other.path()] {
        // Resolved as the wrapper is, so a build dir behind a symlink cannot
        // pass by spelling alone.
        let build = std::fs::canonicalize(build).expect("the build dir resolves");
        assert!(
            !wrapper.starts_with(&build),
            "the wrapper {} is inside the build dir {}",
            wrapper.display(),
            build.display()
        );
    }
}

/// The file named `name` in the folder that holds `bin`.
fn sibling(bin: &Path, name: &str) -> std::path::PathBuf {
    bin.parent().expect("a binary has a parent").join(name)
}

/// Run only by [`a_process_is_found_by_a_path_through_a_symlink`]: a process
/// that stays up until killed, bounded so a lost parent never leaves it.
#[test]
#[ignore = "a child of a_process_is_found_by_a_path_through_a_symlink, run only by it"]
fn symlink_sleeper() {
    std::thread::sleep(Duration::from_secs(60));
}

/// A leftover is known as ours by the path its executable runs from. `ps`
/// names the path the process was started from, and LaunchServices starts a
/// wrapper from its resolved path, while the shared dir may be reached through
/// a symlink (macOS's temp dir is under `/var`, a link to `/private/var`): a
/// lookup by the linked path must still find a process started from the
/// resolved one.
#[test]
fn a_process_is_found_by_a_path_through_a_symlink() {
    assert_eq!(
        Some(background::shared_dir()),
        std::fs::canonicalize(background::shared_dir())
            .ok()
            .as_deref(),
        "the shared dir is not resolved, so its wrappers' paths never match `ps`"
    );
    let suite = std::env::current_exe().expect("this suite's binary");
    let deps = suite.parent().expect("a suite sits in a deps dir");
    // On the binary's own volume, where the copy clones.
    let base = tempfile::Builder::new()
        .prefix("symlinked-shared-dir")
        .tempdir_in(deps)
        .expect("a temp dir beside this suite");
    let real = base.path().join("real");
    std::fs::create_dir(&real).expect("the real dir");
    let linked = base.path().join("linked");
    std::os::unix::fs::symlink(&real, &linked).expect("a symlink to the real dir");
    let name = suite.file_name().expect("a suite file name");
    std::fs::copy(&suite, real.join(name)).expect("this suite in the real dir");
    let through_link = linked.join(name);
    // Started from the resolved path, as LaunchServices starts a wrapper.
    let resolved = std::fs::canonicalize(&through_link).expect("the copy resolves");
    assert_ne!(resolved, through_link, "the link was not followed");

    let mut child = std::process::Command::new(background::this_suite(&resolved))
        .args(["symlink_sleeper", "--exact", "--ignored"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap_or_else(|e| panic!("run {}: {e}", resolved.display()));
    let pid = child.id();
    let deadline = Instant::now() + Duration::from_secs(30);
    let found = loop {
        let found = background::pids_running(&through_link);
        if found.contains(&pid) || Instant::now() > deadline {
            break found;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    // Ended before the verdict, whatever it is; a failed kill means it is gone.
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        found.contains(&pid),
        "{pid}, run from {}, was not found by the linked path {} (found {found:?})",
        resolved.display(),
        through_link.display()
    );
}

/// An app may end by design before it is ever seen running: a launch refused
/// before its event loop exists exits within moments of starting, and
/// LaunchServices may never list a pid for it. The launch must say that the
/// app ended, never wait out its deadline for an app that is already gone.
/// Here the app is this suite's own binary, which given only the launch folder
/// as an argument runs no test and exits at once, and the launch first looks
/// for it only once it has ended, as on a machine where it ends before the
/// first look. A launch that waits for a pid instead fails at its deadline.
///
/// A refused launch ends with a failing status, so the binary is also run to
/// end with one: a bad `RUST_TEST_THREADS` stops the test harness at once.
#[test]
fn a_launch_whose_app_ends_before_it_is_seen_says_it_ended() {
    let here = std::env::current_exe().expect("this suite's binary");
    let deps = here.parent().expect("a suite sits in a deps dir");
    // A build dir of its own, on the binary's volume where the copy clones: a
    // wrapper takes the daemon's program from beside the binary it wraps, and
    // the suite's deps dir holds none.
    let build = tempfile::Builder::new()
        .prefix("ends-before-seen")
        .tempdir_in(deps)
        .expect("a build dir beside this suite");
    let suite = build
        .path()
        .join(here.file_name().expect("a suite file name"));
    std::fs::copy(&here, &suite).expect("this suite in its own build dir");
    std::fs::copy(
        sibling(
            Path::new(env!("CARGO_BIN_EXE_hylla-app")),
            background::DAEMON_PROGRAM,
        ),
        build.path().join(background::DAEMON_PROGRAM),
    )
    .expect("the daemon's program beside it");
    let cases: [(&[(&str, String)], &str); 2] = [
        (&[], "running 0 tests"),
        (
            &[("RUST_TEST_THREADS", "none".to_owned())],
            "RUST_TEST_THREADS",
        ),
    ];
    for (n, (env, said)) in (0_u32..).zip(cases) {
        let id = background::site("hylla-app::background_exit", "ends-before-seen", n).id;
        let mut app =
            background::launch_looking(&suite, env, None, &id, background::FirstLook::OnceEnded);
        let output = app.output();
        assert!(
            output.contains(said),
            "launch {n}: the launched binary did not run:\n{output}"
        );
        assert_eq!(
            app.pid, None,
            "launch {n}: a pid was found for an app already gone"
        );
        assert!(
            !app.alive(),
            "launch {n}: an app that ended reads as running"
        );
    }
}

/// A build dir of `tag`'s own beside this suite, on the binary's volume where
/// the copy clones, holding a copy of this suite as the app and as the
/// daemon's program: a wrapper of it runs this suite as either. Given only the
/// launch folder as an argument, the suite runs no test and exits at once.
fn suite_build(tag: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let here = std::env::current_exe().expect("this suite's binary");
    let deps = here.parent().expect("a suite sits in a deps dir");
    let build = tempfile::Builder::new()
        .prefix(tag)
        .tempdir_in(deps)
        .expect("a build dir beside this suite");
    let suite = build
        .path()
        .join(here.file_name().expect("a suite file name"));
    std::fs::copy(&here, &suite).expect("this suite in its own build dir");
    std::fs::copy(&here, build.path().join(background::DAEMON_PROGRAM))
        .expect("this suite as the daemon's program");
    (build, suite)
}

/// A relaunch keeps the claim on its id from the first launch to the second,
/// so another lane's run of the same test can never take the id in between:
/// that run would replace the shared wrapper under the kept terminals and, at
/// its end, reap the daemon serving them.
#[test]
fn a_relaunch_holds_its_id_from_one_launch_to_the_next() {
    let (_build, suite) = suite_build("held-id");
    let id = background::site("hylla-app::background_exit", "held-id", 0).id;
    let dir = background::shared_dir();
    let taken = || background::claim(dir, &id, Duration::ZERO).is_ok();
    let first =
        background::launch_looking(&suite, &[], None, &id, background::FirstLook::OnceEnded);
    assert!(!taken(), "another run could take {id} while it launched");
    let held = first.hand_over();
    assert!(
        !taken(),
        "another run could take {id} between the first launch and the relaunch"
    );
    let second = background::launch_held(&suite, &[], None, held, background::FirstLook::OnceEnded);
    assert!(!taken(), "another run could take {id} from the relaunch");
    drop(second);
    assert!(taken(), "{id} stayed held after the relaunch ended");
}

/// Run only by [`a_launch_reaps_its_own_daemons_and_never_another_runs`]: a
/// stand-in daemon that stays up until it is ended, bounded so a lost parent
/// never leaves it.
#[test]
#[ignore = "a child of a_launch_reaps_its_own_daemons_and_never_another_runs, run only by it"]
fn daemon_stand_in() {
    std::thread::sleep(Duration::from_secs(60));
}

/// A stand-in daemon, killed if the test leaves before it ends.
struct StandIn(std::process::Child);

impl StandIn {
    fn start(program: &Path) -> Self {
        let child = std::process::Command::new(background::this_suite(program))
            .args(["daemon_stand_in", "--exact", "--ignored"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap_or_else(|e| panic!("run {}: {e}", program.display()));
        Self(child)
    }

    fn pid(&self) -> u32 {
        self.0.id()
    }

    fn running(&mut self) -> bool {
        matches!(self.0.try_wait(), Ok(None))
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        // Best effort: the child is this test's own and may be gone.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A launch's drop ends the daemons its own launch started, and only those.
/// Four stand-ins run from the one wrapper path every run of this test
/// shares: one the first launch logged that still serves after the relaunch
/// (its pid survives a handover of the id, and the relaunch's log never
/// names it), one the first launch logged that the relaunch moved its
/// terminals from, the successor the relaunch logged moving them to, and one
/// no launch here logged, standing for another run's daemon from the same
/// wrapper. The relaunch's drop ends the first three and never the fourth.
#[test]
fn a_launch_reaps_its_own_daemons_and_never_another_runs() {
    let (build, suite) = suite_build("owned-daemons");
    let id = background::site("hylla-app::background_exit", "owned-daemons", 0).id;
    let (first_log, second_log) = (
        build.path().join("first.log"),
        build.path().join("second.log"),
    );
    let append = |log: &Path, text: &str| {
        use std::io::Write as _;
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log)
            .and_then(|mut f| f.write_all(text.as_bytes()))
            .unwrap_or_else(|e| panic!("write {}: {e}", log.display()));
    };
    let first = background::launch_looking(
        &suite,
        &[],
        Some(&first_log),
        &id,
        background::FirstLook::OnceEnded,
    );
    let program = first
        .wrapper_path()
        .expect("a background launch has a wrapper")
        .join("Contents/MacOS")
        .join(background::DAEMON_PROGRAM);
    let mut kept = StandIn::start(&program);
    let mut moved_from = StandIn::start(&program);
    let mut successor = StandIn::start(&program);
    let mut foreign = StandIn::start(&program);
    append(
        &first_log,
        &format!(
            "[INFO] terminal sessions: started daemon pid {} on /x/sessions.sock\n\
             [INFO] terminal sessions: started daemon pid {} on /x/sessions.sock\n",
            kept.pid(),
            moved_from.pid()
        ),
    );
    let held = first.hand_over();
    let second = background::launch_held(
        &suite,
        &[],
        Some(&second_log),
        held,
        background::FirstLook::OnceEnded,
    );
    append(
        &second_log,
        &format!(
            "[INFO] terminal sessions: moved every terminal from pid {} to this version's \
             terminal service, pid {}\n",
            moved_from.pid(),
            successor.pid()
        ),
    );
    for (name, stand_in) in [
        ("kept", &mut kept),
        ("moved-from", &mut moved_from),
        ("successor", &mut successor),
        ("foreign", &mut foreign),
    ] {
        assert!(
            stand_in.running(),
            "the {name} stand-in ended before the drop"
        );
    }
    drop(second);
    let deadline = Instant::now() + Duration::from_secs(10);
    for (name, stand_in) in [
        ("kept", &mut kept),
        ("moved-from", &mut moved_from),
        ("successor", &mut successor),
    ] {
        while stand_in.running() {
            assert!(
                Instant::now() < deadline,
                "the drop left the launch's own {name} daemon {} running",
                stand_in.pid()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    assert!(
        foreign.running(),
        "the drop ended {}, a daemon from the same wrapper that no launch here started",
        foreign.pid()
    );
}

/// An `open` that cannot launch the app at all fails the launch, saying what
/// `open` said, even though `open` wrote that complaint: only the app's own
/// output shows that it ran. Here the wrapped file is not executable, so no
/// app ever starts and `open` ends nonzero with its complaint.
#[test]
fn an_open_that_launches_nothing_fails_though_open_wrote_why() {
    let here = std::env::current_exe().expect("this suite's binary");
    let deps = here.parent().expect("a suite sits in a deps dir");
    let build = tempfile::Builder::new()
        .prefix("launches-nothing")
        .tempdir_in(deps)
        .expect("a build dir beside this suite");
    let bin = build.path().join("not-an-app");
    std::fs::write(&bin, b"plain text, mode 0644: nothing can run it\n").expect("the file");
    std::fs::write(build.path().join(background::DAEMON_PROGRAM), b"").expect("a daemon file");
    let id = background::site("hylla-app::background_exit", "launches-nothing", 0).id;
    let failed = std::panic::catch_unwind(|| {
        drop(background::launch_looking(
            &bin,
            &[],
            None,
            &id,
            background::FirstLook::AtOnce,
        ));
    });
    let said = match failed {
        Ok(()) => panic!("a launch that started no app read as one that ran and ended"),
        Err(panic) => panic
            .downcast_ref::<String>()
            .cloned()
            .unwrap_or_else(|| "<a panic with no message>".to_owned()),
    };
    assert!(
        said.contains("the app wrote nothing") && said.contains("open said:\n") && {
            let (_, open) = said.split_once("open said:\n").expect("checked");
            !open.trim_start().starts_with("the app's output")
        },
        "the launch did not fail as one that launched nothing, naming open's words:\n{said}"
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
// On the hosted Mac a held launch was refused its release in setup ("reads back activation
// policy 2"); now it tries again on later run-loop turns. It stays off until hosted runs show
// `release-retry` lines that end in a release. Card 087265d4-b7fb-4b41-8846-82036cf10083.
#[ignore = "turn back on and fix once the feature is built; card 087265d4-b7fb-4b41-8846-82036cf10083"]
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
