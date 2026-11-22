//! Each run's owned folders, through the admission tests' harness: made fresh and owner-only once
//! the run's claim is recorded, handed to the runner as the run's `CARGO_HOME`, `HOME` and
//! `TMPDIR` in the very env and working directory the submit check admitted, removed once the
//! claim is recorded free, and kept with a claim an uncertain end holds until a reconcile frees it.
//! A leftover the make refused is never removed, and a restart removes only folders whose run's
//! claim is no longer open.

use std::io::Cursor;

use super::admission_tests::{Harness, audit_lines, held_ids};
use super::*;
use crate::heavy_queue::store::{FailWrite, WriteStep};

fn mode(path: &Path) -> u32 {
    fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777
}

/// The run the runner was handed for `id`.
fn handed(h: &Harness, id: RunId) -> StartRun {
    let runs = h.runner.runs.lock().unwrap();
    runs.iter()
        .find(|run| run.id == id)
        .cloned()
        .unwrap_or_else(|| panic!("run {id} was never handed to the runner"))
}

/// The requester hears the fixed admission reason; the `admission-failed` audit line of `id`
/// keeps why the run's folders could not be made.
fn assert_folders_failure_audited(h: &Harness, id: RunId, reason: &str) {
    assert_eq!(reason, ADMISSION_FAILED);
    let failed = audit_lines(h, "admission-failed");
    assert!(
        failed.iter().any(|line| line["id"] == id.to_string()
            && line["error"]
                .as_str()
                .is_some_and(|e| e.contains("owned folders"))),
        "{failed:?}"
    );
}

fn ended(reply: Reply, state: State) {
    match reply {
        Reply::End { state: got, .. } if got == state => {}
        other => panic!("not a {state} end: {other:?}"),
    }
}

#[test]
fn a_run_gets_fresh_private_folders_in_its_env_and_they_go_when_its_claim_is_freed() {
    let h = Harness::start(&["ada"]);
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let run = handed(&h, a);
    let home = run.admitted.home.clone();
    assert_eq!(home, RunHome::of(&h.config.state_dir, "ada", "k1"));
    assert_eq!(mode(&home.root), 0o700);
    assert_eq!(mode(&home.cargo_home()), 0o700);
    assert_eq!(mode(&home.home()), 0o500);
    assert_eq!(fs::read_dir(home.cargo_home()).unwrap().count(), 0);
    assert_eq!(fs::read_dir(home.home()).unwrap().count(), 0);
    let env = &run.admitted.env;
    assert_eq!(env["CARGO_HOME"], home.cargo_home().display().to_string());
    assert_eq!(env["HOME"], home.home().display().to_string());
    assert_eq!(env["TMPDIR"], home.tmp().display().to_string());
    assert_eq!(mode(&home.tmp()), 0o700);
    assert_eq!(env["CARGO_NET_OFFLINE"], "true");
    // What the runner got is what the submit check admitted, env and working directory alike.
    let request = Request {
        holder: "ada".into(),
        key: "k1".into(),
        checkout: h.config.holders["ada"].clone(),
        argv: ["cargo", "check", "--locked", "-p", "xtask"]
            .map(String::from)
            .to_vec(),
        env: Default::default(),
    };
    let service = h.service.as_ref().unwrap();
    let facts = service.shared.facts.read(&h.config, &request);
    let checked = request::check(&h.config, &request, &facts).unwrap();
    assert_eq!(run.admitted, checked);
    assert_eq!(run.admitted.cwd, facts.job.unwrap().cwd);

    // Whatever cargo leaves in its home goes with the folders.
    fs::create_dir_all(home.cargo_home().join("registry")).unwrap();
    h.runner.finish(a);
    ended(h.wait("ada", a), State::Ok);
    assert!(!home.root.exists(), "{}", home.root.display());
}

#[test]
fn an_uncertain_end_keeps_the_folders_with_its_held_claim() {
    let h = Harness::start(&["ada"]);
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let home = handed(&h, a).admitted.home;
    h.runner.finish_held(a, "group-live");
    ended(h.wait("ada", a), State::Ok);
    assert_eq!(held_ids(&h.list()), vec![a]);
    assert!(home.cargo_home().is_dir(), "kept with the held claim");
    assert!(home.home().is_dir());
}

#[test]
fn a_failed_admission_keeps_the_folders_until_a_reconcile_frees_the_claim() {
    let h = Harness::start(&["ada"]);
    // The admission fails after the folders were made, before the runner is called.
    h.fail_next_write(FailWrite {
        into: State::Spawning,
        lock_line: false,
        step: WriteStep::Meta,
    });
    let a = h.submit("ada", "k1");
    ended(h.wait("ada", a), State::Cancelled);
    let home = RunHome::of(&h.config.state_dir, "ada", "k1");
    assert!(home.cargo_home().is_dir(), "kept with the claim");
    let mut out = Vec::new();
    h.service
        .as_ref()
        .unwrap()
        .console(
            Cursor::new(format!("reconcile {a}\n{a}\n").into_bytes()),
            &mut out,
            true,
        )
        .unwrap();
    let out = String::from_utf8(out).unwrap();
    assert!(out.contains("released its lock"), "{out}");
    assert!(!home.root.exists(), "{}", home.root.display());
}

#[test]
fn folders_that_cannot_be_made_fail_the_admission_and_keep_the_claim() {
    let h = Harness::start(&["ada"]);
    // A file where the holder's folder goes: nothing can be made under it.
    let homes = h.config.state_dir.join(request::RUN_HOMES_DIR);
    fs::create_dir_all(&homes).unwrap();
    fs::write(homes.join("ada"), "").unwrap();
    let a = h.submit("ada", "k1");
    match h.wait("ada", a) {
        Reply::End {
            state: State::Cancelled,
            reason: Some(reason),
            ..
        } => assert_folders_failure_audited(&h, a, &reason),
        other => panic!("not a cancelled admission: {other:?}"),
    }
    assert!(h.runner.starts().is_empty(), "the runner was never called");
    assert_eq!(held_ids(&h.list()), vec![a]);
    assert_eq!(h.audit_events("admission-failed", a), 1);
}

#[test]
fn a_leftover_a_make_refused_is_never_removed_by_the_reconcile() {
    let h = Harness::start(&["ada"]);
    let home = RunHome::of(&h.config.state_dir, "ada", "k1");
    // A folder already where the run's go, which the stand-in facts do not look for, as one that
    // appears between the dispatch recheck and the make.
    fs::create_dir_all(home.cargo_home()).unwrap();
    fs::write(home.cargo_home().join("keep"), "").unwrap();
    let a = h.submit("ada", "k1");
    match h.wait("ada", a) {
        Reply::End {
            state: State::Cancelled,
            reason: Some(reason),
            ..
        } => assert_folders_failure_audited(&h, a, &reason),
        other => panic!("not a cancelled admission: {other:?}"),
    }
    let mut out = Vec::new();
    h.service
        .as_ref()
        .unwrap()
        .console(
            Cursor::new(format!("reconcile {a}\n{a}\n").into_bytes()),
            &mut out,
            true,
        )
        .unwrap();
    let out = String::from_utf8(out).unwrap();
    assert!(out.contains("released its lock"), "{out}");
    assert!(
        home.cargo_home().join("keep").exists(),
        "the leftover stays"
    );
    assert_eq!(h.audit_events("home-left", a), 1);
}

#[test]
fn a_restart_removes_folders_whose_claim_closed_and_keeps_the_rest() {
    let mut h = Harness::start(&["ada", "bo"]);
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let held = handed(&h, a).admitted.home;
    h.runner.finish_held(a, "group-live");
    ended(h.wait("ada", a), State::Ok);
    // A run whose release was recorded but whose folders were never removed, as after a crash
    // between the two, and a folder no run of this service made.
    let closed = RunHome::of(&h.config.state_dir, "bo", "gone");
    run_home::create(&closed, "r999").unwrap();
    let unowned = RunHome::of(&h.config.state_dir, "bo", "stray");
    fs::create_dir_all(unowned.cargo_home()).unwrap();
    h.restart();
    assert!(!closed.root.exists(), "{}", closed.root.display());
    assert!(held.cargo_home().is_dir(), "kept with the held claim");
    assert!(unowned.cargo_home().is_dir(), "never removed");
}
