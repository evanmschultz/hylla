//! The fixture runner's owner, scan and profile through a stand-in kernel: no process starts.

use std::collections::{HashMap, VecDeque};

use super::*;

const PID: i32 = 4242;
const OWN: i32 = 100;
const START: u64 = 1_800_000_000_000_000;
const SRUN: u32 = 2;
const BOUND: Duration = Duration::from_millis(20);

fn info(status: u32) -> ProcInfo {
    ProcInfo {
        ppid: OWN,
        pgid: PID,
        status,
        start: START,
    }
}

/// One answer of the group listing.
enum Group {
    Pids(Vec<i32>),
    /// As many pids as the buffer holds.
    Full,
    Fails(i32),
}

/// A scripted kernel: events come in order, and every syscall is logged.
struct Fake {
    events: VecDeque<Option<Event>>,
    /// Events that arrive right after a kill, before anything else.
    after_kill: Vec<Event>,
    /// Each pid's answers; the last one repeats.
    infos: HashMap<i32, VecDeque<Result<ProcInfo, i32>>>,
    groups: VecDeque<Group>,
    capacities: Vec<usize>,
    reap: Result<Wait, i32>,
    kept: Result<bool, i32>,
    kills: Vec<i32>,
    log: Vec<&'static str>,
    blocking_waits: usize,
    panic_on_event: bool,
}

impl Fake {
    fn new(events: &[Option<Event>]) -> Self {
        Self {
            events: events.iter().copied().collect(),
            after_kill: Vec::new(),
            infos: HashMap::from([(PID, VecDeque::from([Ok(info(SRUN))]))]),
            groups: VecDeque::new(),
            capacities: Vec::new(),
            reap: Ok(Wait::Exited(0)),
            kept: Ok(true),
            kills: Vec::new(),
            log: Vec::new(),
            blocking_waits: 0,
            panic_on_event: false,
        }
    }

    fn infos(mut self, pid: i32, answers: &[Result<ProcInfo, i32>]) -> Self {
        self.infos.insert(pid, answers.iter().copied().collect());
        self
    }

    fn groups(mut self, groups: Vec<Group>) -> Self {
        self.groups = groups.into();
        self
    }
}

impl Sys for Fake {
    fn own_pid(&self) -> i32 {
        OWN
    }

    fn watch_exit(&mut self, _pid: i32) -> Result<(), i32> {
        Ok(())
    }

    fn next_event(&mut self, timeout: Option<Duration>) -> Result<Option<Event>, i32> {
        assert!(!self.panic_on_event, "the stand-in kernel fails the owner");
        if timeout.is_none() {
            self.blocking_waits += 1;
        }
        let next = self.events.pop_front();
        if next == Some(Some(Event::Exit)) {
            self.log.push("exit-event");
        }
        match next {
            Some(event) => Ok(event),
            // A script that ran out never blocks a test.
            None if timeout.is_none() => Err(libc::EIO),
            None => Ok(None),
        }
    }

    fn reap(&mut self, _pid: i32) -> Result<Wait, i32> {
        self.log.push("reap");
        self.reap
    }

    fn proc_info(&mut self, pid: i32) -> Result<ProcInfo, i32> {
        let Some(answers) = self.infos.get_mut(&pid) else {
            return Err(libc::ESRCH);
        };
        if answers.len() > 1 {
            answers.pop_front().unwrap()
        } else {
            answers.front().copied().unwrap_or(Err(libc::ESRCH))
        }
    }

    fn group_pids(&mut self, _pgid: i32, capacity: usize) -> Result<Vec<i32>, i32> {
        self.capacities.push(capacity);
        match self.groups.pop_front() {
            None => Ok(Vec::new()),
            Some(Group::Pids(pids)) => Ok(pids),
            Some(Group::Full) => Ok(vec![77; capacity]),
            Some(Group::Fails(errno)) => Err(errno),
        }
    }

    fn children_kept(&mut self) -> Result<bool, i32> {
        self.kept
    }

    fn terminate(&mut self, pid: i32) -> Result<(), i32> {
        assert!(
            !self.log.contains(&"reap"),
            "a signal after the reap could reach a reused pid"
        );
        self.log.push("kill");
        self.kills.push(pid);
        for event in self.after_kill.drain(..).rev() {
            self.events.push_front(Some(event));
        }
        Ok(())
    }
}

fn watch(recorded: bool) -> Watch {
    Watch {
        pid: PID,
        identity: Identity::Proven(info(SRUN)),
        recorded,
        watch: Ok(()),
    }
}

const EXIT: Option<Event> = Some(Event::Exit);
const EOF: Option<Event> = Some(Event::Eof);
const CANCEL: Option<Event> = Some(Event::Cancel);
const NONE: Option<Event> = None;

#[test]
fn a_clean_run_is_released_after_a_blocking_wait_that_follows_note_exit() {
    let mut sys = Fake::new(&[EXIT, EOF]);
    let owned = own(&mut sys, &watch(true), BOUND);
    assert_eq!(owned.end, Final::Released(0));
    assert!(owned.eof);
    assert_eq!(sys.log, ["exit-event", "reap"]);
    assert_eq!(sys.blocking_waits, 1);
    assert!(sys.kills.is_empty());
}

#[test]
fn any_exit_code_is_released_once_the_evidence_holds() {
    let mut sys = Fake::new(&[EXIT, EOF]);
    sys.reap = Ok(Wait::Exited(101));
    assert_eq!(own(&mut sys, &watch(true), BOUND).end, Final::Released(101));
}

#[test]
fn a_watch_refused_with_esrch_goes_straight_to_the_reap() {
    let mut sys = Fake::new(&[EOF]);
    let w = Watch {
        watch: Err(libc::ESRCH),
        ..watch(true)
    };
    assert_eq!(own(&mut sys, &w, BOUND).end, Final::Released(0));
    assert_eq!(sys.blocking_waits, 0);
    assert_eq!(sys.log, ["reap"]);
}

#[test]
fn any_other_watch_error_keeps_the_claim() {
    let mut sys = Fake::new(&[EOF]);
    let w = Watch {
        watch: Err(libc::EACCES),
        ..watch(true)
    };
    assert_eq!(
        own(&mut sys, &w, BOUND).end,
        Final::ExitHeld(0, WATCH_UNCERTAIN)
    );
    assert_eq!(sys.blocking_waits, 0);
}

#[test]
fn no_eof_keeps_the_claim() {
    let mut sys = Fake::new(&[EXIT]);
    let owned = own(&mut sys, &watch(true), BOUND);
    assert_eq!(owned.end, Final::ExitHeld(0, NO_EOF));
    assert!(!owned.eof);
}

#[test]
fn a_signal_exit_keeps_the_claim() {
    let mut sys = Fake::new(&[EXIT, EOF]);
    sys.reap = Ok(Wait::NotExited);
    assert_eq!(
        own(&mut sys, &watch(true), BOUND).end,
        Final::FailedHeld(NOT_EXITED)
    );
}

#[test]
fn a_child_that_is_not_ours_keeps_the_claim() {
    let mut sys = Fake::new(&[EXIT, EOF]);
    sys.reap = Err(libc::ECHILD);
    assert_eq!(
        own(&mut sys, &watch(true), BOUND).end,
        Final::FailedHeld(NOT_OUR_CHILD)
    );

    // A parent or group that is not ours at the spawn: never signalled, never released.
    let w = Watch {
        identity: Identity::Mismatch,
        recorded: false,
        ..watch(true)
    };
    let mut sys = Fake::new(&[EXIT, EOF]);
    assert_eq!(
        own(&mut sys, &w, BOUND).end,
        Final::ExitHeld(0, NOT_OUR_CHILD)
    );
    assert!(sys.kills.is_empty(), "{:?}", sys.kills);

    // An accepted cancel of such a run ends cancelled, still unsignalled, with the code kept.
    let mut sys = Fake::new(&[CANCEL, NONE, EXIT, EOF]);
    assert_eq!(own(&mut sys, &w, BOUND).end, Final::Cancelled(Some(0)));
    assert!(sys.kills.is_empty(), "{:?}", sys.kills);
}

#[test]
fn a_zombie_group_is_released() {
    let mut sys = Fake::new(&[EXIT, EOF])
        .groups(vec![Group::Pids(vec![77])])
        .infos(77, &[Ok(info(SZOMB))]);
    assert_eq!(own(&mut sys, &watch(true), BOUND).end, Final::Released(0));
}

#[test]
fn a_group_member_that_is_not_a_zombie_keeps_the_claim() {
    let mut sys = Fake::new(&[EXIT, EOF])
        .groups(vec![Group::Pids(vec![77])])
        .infos(77, &[Ok(info(SRUN))]);
    assert_eq!(
        own(&mut sys, &watch(true), BOUND).end,
        Final::ExitHeld(0, GROUP_LIVE)
    );
}

#[test]
fn a_failed_group_read_keeps_the_claim() {
    let mut sys = Fake::new(&[EXIT, EOF]).groups(vec![Group::Fails(libc::EPERM)]);
    assert_eq!(
        own(&mut sys, &watch(true), BOUND).end,
        Final::ExitHeld(0, GROUP_LIVE)
    );

    let mut sys = Fake::new(&[EXIT, EOF])
        .groups(vec![Group::Pids(vec![77])])
        .infos(77, &[Err(libc::EPERM)]);
    assert_eq!(
        own(&mut sys, &watch(true), BOUND).end,
        Final::ExitHeld(0, GROUP_LIVE)
    );
}

#[test]
fn a_full_scan_buffer_grows_and_retries_and_a_still_full_one_keeps_the_claim() {
    let mut sys = Fake::new(&[EXIT, EOF]).groups(vec![Group::Full, Group::Pids(Vec::new())]);
    assert_eq!(own(&mut sys, &watch(true), BOUND).end, Final::Released(0));
    assert_eq!(sys.capacities, [SCAN_START, SCAN_START * 4]);

    let full = (0..=SCAN_RETRIES).map(|_| Group::Full).collect();
    let mut sys = Fake::new(&[EXIT, EOF]).groups(full);
    assert_eq!(
        own(&mut sys, &watch(true), BOUND).end,
        Final::ExitHeld(0, GROUP_LIVE)
    );
    assert_eq!(
        sys.capacities,
        [SCAN_START, SCAN_START * 4, SCAN_START * 16, SCAN_START * 64]
    );
}

#[test]
fn a_member_gone_before_its_read_is_rescanned_a_bounded_number_of_times() {
    let mut sys = Fake::new(&[EXIT, EOF])
        .groups(vec![Group::Pids(vec![77]), Group::Pids(Vec::new())])
        .infos(77, &[Err(libc::ESRCH)]);
    assert_eq!(own(&mut sys, &watch(true), BOUND).end, Final::Released(0));
    assert_eq!(sys.capacities.len(), 2);

    let always = (0..=ESRCH_RESCANS).map(|_| Group::Pids(vec![77])).collect();
    let mut sys = Fake::new(&[EXIT, EOF])
        .groups(always)
        .infos(77, &[Err(libc::ESRCH)]);
    assert_eq!(
        own(&mut sys, &watch(true), BOUND).end,
        Final::ExitHeld(0, GROUP_LIVE)
    );
    assert_eq!(sys.capacities.len(), ESRCH_RESCANS + 1);
}

#[test]
fn a_cancel_sends_the_leader_one_sigterm_and_ends_cancelled_with_the_claim_kept() {
    let mut sys = Fake::new(&[CANCEL, NONE, CANCEL, EXIT, EOF]);
    sys.reap = Ok(Wait::NotExited);
    let owned = own(&mut sys, &watch(true), BOUND);
    assert_eq!(owned.end, Final::Cancelled(None));
    assert_eq!(sys.kills, [PID]);
    assert_eq!(owned.signals, 1);
}

#[test]
fn an_accepted_cancel_is_cancelled_even_on_exit_0_with_the_code_kept() {
    let mut sys = Fake::new(&[CANCEL, NONE, EXIT, EOF]);
    assert_eq!(
        own(&mut sys, &watch(true), BOUND).end,
        Final::Cancelled(Some(0))
    );
}

#[test]
fn a_cancel_after_the_exit_event_sends_nothing() {
    let mut sys = Fake::new(&[EXIT, CANCEL, EOF]);
    assert_eq!(
        own(&mut sys, &watch(true), BOUND).end,
        Final::Cancelled(Some(0))
    );
    assert!(sys.kills.is_empty(), "{:?}", sys.kills);
}

#[test]
fn a_drain_that_finds_the_exit_sends_nothing() {
    let mut sys = Fake::new(&[CANCEL, EXIT, EOF]);
    assert_eq!(
        own(&mut sys, &watch(true), BOUND).end,
        Final::Cancelled(Some(0))
    );
    assert!(sys.kills.is_empty(), "{:?}", sys.kills);
}

#[test]
fn note_exit_between_the_drain_and_the_kill_means_one_signal_to_our_own_zombie() {
    let mut sys = Fake::new(&[CANCEL, NONE]);
    sys.after_kill = vec![Event::Exit, Event::Eof];
    let owned = own(&mut sys, &watch(true), BOUND);
    assert_eq!(sys.kills, [PID], "at most one signal");
    assert_eq!(sys.log, ["kill", "exit-event", "reap"]);
    assert_eq!(owned.end, Final::Cancelled(Some(0)), "the claim is kept");
}

#[test]
fn a_start_time_mismatch_sends_no_signal() {
    let other = ProcInfo {
        start: START + 1,
        ..info(SRUN)
    };
    let mut sys = Fake::new(&[CANCEL, NONE, EXIT, EOF]).infos(PID, &[Ok(other)]);
    assert_eq!(
        own(&mut sys, &watch(true), BOUND).end,
        Final::Cancelled(Some(0))
    );
    assert!(sys.kills.is_empty(), "{:?}", sys.kills);
}

#[test]
fn another_parent_or_group_at_the_cancel_sends_no_signal() {
    for now in [
        ProcInfo {
            ppid: 1,
            ..info(SRUN)
        },
        ProcInfo {
            pgid: PID + 1,
            ..info(SRUN)
        },
    ] {
        let mut sys = Fake::new(&[CANCEL, NONE, EXIT, EOF]).infos(PID, &[Ok(now)]);
        own(&mut sys, &watch(true), BOUND);
        assert!(sys.kills.is_empty(), "{now:?}: {:?}", sys.kills);
    }
}

#[test]
fn sigchld_ignored_or_nocldwait_refuses_the_start_and_any_signal() {
    let mut sys = Fake::new(&[]);
    sys.kept = Ok(false);
    assert!(check_children_kept(&mut sys).is_err());
    sys.kept = Err(libc::EINVAL);
    assert!(check_children_kept(&mut sys).is_err());
    sys.kept = Ok(true);
    assert!(check_children_kept(&mut sys).is_ok());

    let mut sys = Fake::new(&[CANCEL, NONE, EXIT, EOF]);
    sys.kept = Ok(false);
    own(&mut sys, &watch(true), BOUND);
    assert!(sys.kills.is_empty(), "{:?}", sys.kills);
}

#[test]
fn a_pid_of_1_or_our_own_is_never_signalled() {
    for pid in [1, OWN] {
        let mut sys = Fake::new(&[CANCEL, NONE, EXIT, EOF]).infos(pid, &[Ok(info(SRUN))]);
        let w = Watch { pid, ..watch(true) };
        own(&mut sys, &w, BOUND);
        assert!(sys.kills.is_empty(), "{pid}: {:?}", sys.kills);
    }
}

#[test]
fn a_failed_spawn_record_sends_one_sigterm_reaps_and_keeps_the_claim() {
    let mut sys = Fake::new(&[NONE, EXIT, EOF]);
    sys.reap = Ok(Wait::NotExited);
    let owned = own(&mut sys, &watch(false), BOUND);
    assert_eq!(owned.end, Final::FailedHeld(SPAWN_UNRECORDED));
    assert_eq!(sys.kills, [PID]);
    assert_eq!(sys.log, ["kill", "exit-event", "reap"]);

    // Exit 0 after the record failed is still held.
    let mut sys = Fake::new(&[NONE, EXIT, EOF]);
    assert_eq!(
        own(&mut sys, &watch(false), BOUND).end,
        Final::FailedHeld(SPAWN_UNRECORDED)
    );

    // An identity the table would not give is never signalled.
    let mut sys = Fake::new(&[EXIT, EOF]);
    let w = Watch {
        identity: Identity::Unreadable,
        ..watch(false)
    };
    assert_eq!(
        own(&mut sys, &w, BOUND).end,
        Final::FailedHeld(SPAWN_UNRECORDED)
    );
    assert!(sys.kills.is_empty(), "{:?}", sys.kills);
}

#[test]
fn an_owner_that_panics_keeps_the_claim() {
    let mut sys = Fake::new(&[EXIT, EOF]);
    sys.panic_on_event = true;
    let owned = own_guarded(&mut sys, &watch(true), BOUND);
    assert_eq!(owned.end, Final::FailedHeld(OWNER_FAILED));
    assert!(!owned.eof);
    assert!(sys.kills.is_empty());
}

#[test]
fn a_cancel_is_a_message_on_the_runs_kqueue_and_signals_nothing() {
    let kq = Arc::new(Kqueue::new().unwrap());
    let mut sys = RealSys::new(Arc::clone(&kq));
    assert_eq!(sys.next_event(Some(Duration::ZERO)), Ok(None));
    kq.cancel().unwrap();
    assert_eq!(
        sys.next_event(Some(Duration::from_secs(5))),
        Ok(Some(Event::Cancel))
    );
    kq.eof().unwrap();
    assert_eq!(
        sys.next_event(Some(Duration::from_secs(5))),
        Ok(Some(Event::Eof))
    );
    assert_eq!(sys.next_event(Some(Duration::ZERO)), Ok(None));
}

fn inputs() -> ProfileInputs {
    ProfileInputs {
        root: PathBuf::from("/tmp/hq/root"),
        pkg: PathBuf::from("/tmp/hq/root/pkg"),
        run: PathBuf::from("/tmp/hq/root/a/run"),
        tc: PathBuf::from("/opt/tc/1.99.0-aarch64-apple-darwin"),
    }
}

#[test]
fn the_profile_denies_by_default_first_imports_dyld_support_and_allows_no_network() {
    let text = inputs().render().unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines[..3],
        [
            "(version 1)",
            "(deny default)",
            "(import \"dyld-support.sb\")"
        ]
    );
    assert!(text.contains("(deny network*)"));
    for absent in [
        "(allow network",
        "string-append",
        "bsd.sb",
        "system.sb",
        "sysctl-name-prefix",
        "mach-lookup",
        "/tmp/hq",
        "/opt/tc",
    ] {
        assert!(!text.contains(absent), "{absent:?} in\n{text}");
    }
}

#[test]
fn the_config_denies_come_after_every_allow() {
    let text = inputs().render().unwrap();
    let deny = text
        .find("(deny file-read* file-test-existence file-write*")
        .unwrap();
    let last_allow = text.rfind("(allow ").unwrap();
    assert!(last_allow < deny, "{text}");
    let params = inputs().params().unwrap();
    for (name, _) in params.iter().filter(|(name, _)| name.starts_with("CFG")) {
        let at = text.find(&format!("(param \"{name}\")")).unwrap();
        assert!(at > deny, "{name} is outside the deny");
    }
}

#[test]
fn every_cargo_config_in_run_its_ancestors_and_cargo_home_is_a_denied_parameter() {
    let params = inputs().params().unwrap();
    let denied: Vec<&Path> = params
        .iter()
        .filter(|(name, _)| name.starts_with("CFG"))
        .map(|(_, path)| path.as_path())
        .collect();
    for dir in [
        "/tmp/hq/root/a/run",
        "/tmp/hq/root/a",
        "/tmp/hq/root",
        "/tmp/hq",
        "/tmp",
        "/",
    ] {
        for name in ["config.toml", "config"] {
            let file = Path::new(dir).join(".cargo").join(name);
            assert!(
                denied.contains(&file.as_path()),
                "{} is not denied",
                file.display()
            );
        }
    }
    for name in ["config.toml", "config"] {
        let file = Path::new("/tmp/hq/root/a/run/cargo-home").join(name);
        assert!(
            denied.contains(&file.as_path()),
            "{} is not denied",
            file.display()
        );
    }
}

#[test]
fn every_parameter_is_separate_absolute_non_empty_and_named_once() {
    let params = inputs().params().unwrap();
    let mut names: Vec<&str> = params.iter().map(|(name, _)| name.as_str()).collect();
    for (name, path) in &params {
        assert!(check_path(path).is_ok(), "{name}: {}", path.display());
    }
    let ancestors: Vec<&Path> = params
        .iter()
        .filter(|(name, _)| name.starts_with("ANC"))
        .map(|(_, path)| path.as_path())
        .collect();
    for dir in ["/", "/tmp/hq/root", "/tmp/hq/root/a", "/opt/tc"] {
        assert!(
            ancestors.contains(&Path::new(dir)),
            "{dir} has no metadata grant"
        );
    }
    assert!(!ancestors.contains(&Path::new("/tmp/hq/root/a/run")));
    let count = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), count, "a parameter name repeats");
    let text = inputs().render().unwrap();
    for name in [
        "TC_CARGO",
        "TC_RUSTC",
        "TC",
        "PKG",
        "RUN",
        "PKG_TARGET",
        "RUN_TMP",
        "CARGO_HOME",
    ] {
        assert!(text.contains(&format!("(param \"{name}\")")), "{name}");
    }
}

#[test]
fn every_sysctl_name_is_listed_by_name() {
    let text = inputs().render().unwrap();
    let mut seen = std::collections::BTreeSet::new();
    for name in SYSCTL_NAMES {
        assert!(!name.contains('*') && !name.ends_with('.'), "{name}");
        assert!(seen.insert(name), "{name} repeats");
        assert!(
            text.contains(&format!("(sysctl-name \"{name}\")")),
            "{name}"
        );
    }
}

#[test]
fn a_path_outside_the_charset_or_not_absolute_is_refused() {
    for bad in [
        "",
        "relative/x",
        "/tmp/a b",
        "/tmp/../x",
        "/tmp/a\"b",
        "/tmp/(x)",
        "/tmp/a;b",
    ] {
        assert!(check_path(Path::new(bad)).is_err(), "{bad:?}");
    }
    assert!(check_path(Path::new("/tmp/a-b_c.d/E9")).is_ok());
    let bad = ProfileInputs {
        root: PathBuf::from("/tmp/hq root"),
        ..inputs()
    };
    assert!(bad.params().is_err());
    assert!(bad.render().is_err());
}

#[test]
fn a_toolchain_not_1_99_or_a_proxy_is_refused() {
    let good_rustc = "rustc 1.99.0 (abc 2026-09-28)\nrelease: 1.99.0\nhost: aarch64-apple-darwin\n";
    let good_cargo = "cargo 1.99.0 (def 2026-09-20)\n";
    assert!(check_versions(good_rustc, good_cargo).is_ok());
    assert!(check_versions("release: 1.98.0\n", good_cargo).is_err());
    assert!(check_versions(good_rustc, "cargo 1.98.0 (x)\n").is_err());
    assert!(check_versions(good_rustc, "cargo 1.99.01\n").is_err());

    let tc = Path::new("/opt/tc");
    let cargo = tc.join("bin").join("cargo");
    assert!(check_tool_path(tc, &cargo, &cargo, true).is_ok());
    let proxy = Path::new("/opt/rustup/bin/rustup");
    assert!(check_tool_path(tc, &cargo, proxy, true).is_err());
    assert!(check_tool_path(tc, &cargo, &tc.join("lib").join("cargo"), true).is_err());
    assert!(check_tool_path(tc, &cargo, &cargo, false).is_err());
}

#[test]
fn a_run_folder_outside_the_root_or_inside_its_pkg_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    for run in [
        PathBuf::from("/elsewhere/run"),
        root.clone(),
        root.join("pkg").join("run"),
    ] {
        assert!(Layout::create(&root, &run).is_err(), "{}", run.display());
    }
    assert!(!root.join("outside").exists(), "nothing was made");
}
