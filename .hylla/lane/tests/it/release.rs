//! `lane release`: worktrunk removes a clean lane; the main and gate checkouts, a dirty lane and a
//! lane with open files are refused.

use crate::common;

use std::process::{Child, Command};

use common::{Fixture, REFUSED, code, stderr, stdout};

/// A child process stopped and reaped when the test ends, pass or fail.
struct Reaped(Child);

impl Drop for Reaped {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn the_main_and_gate_checkouts_are_never_released() {
    let fx = Fixture::new();
    let out = fx.lane(&fx.main, &["release", "--as", "orch", fx.main.as_str()]);
    assert_eq!(code(&out), REFUSED, "{}", stderr(&out));
    let marked = fx.make_lane("marked");
    fx.write(&marked, ".hylla/gate-checkout", "");
    let out = fx.lane(&fx.main, &["release", "--as", "orch", marked.as_str()]);
    assert_eq!(code(&out), REFUSED, "{}", stderr(&out));
    let named = fx.make_lane("batch3");
    let out = fx.lane(&fx.main, &["release", "--as", "orch", named.as_str()]);
    assert_eq!(code(&out), REFUSED, "{}", stderr(&out));
    assert!(stderr(&out).contains("gate checkout"), "{}", stderr(&out));
    assert!(marked.is_dir() && named.is_dir());
    assert!(!fx.wt_calls().iter().any(|c| c.contains(" remove ")));
}

#[test]
fn a_clean_lane_goes_through_worktrunk_without_force_and_takes_its_owner_record() {
    let fx = Fixture::new();
    let lane = fx.make_lane("done-l");
    fx.set_owner("done-l", "astra5c");
    let out = fx.lane(&fx.main, &["release", "--as", "orch", lane.as_str()]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert!(stdout(&out).contains("deleted"), "{}", stdout(&out));
    let calls = fx.wt_calls();
    let remove: Vec<&String> = calls.iter().filter(|c| c.contains(" remove ")).collect();
    assert_eq!(
        remove,
        [&format!(
            "-C {} remove {lane} --foreground --yes --format json",
            fx.main
        )],
        "{calls:?}"
    );
    assert!(
        !calls
            .iter()
            .any(|c| c.contains("--force") || c.contains(" -D"))
    );
    assert!(!lane.exists());
    assert_eq!(fx.owner("done-l"), None);
}

#[test]
fn an_unmerged_branch_is_kept_with_its_owner() {
    let fx = Fixture::new();
    let lane = fx.make_lane("work-l");
    fx.set_owner("work-l", "astra5c");
    fx.commit_in(&lane, "w.txt", "work\n");
    let out = fx.lane(&fx.main, &["release", "--as", "orch", lane.as_str()]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert!(
        stdout(&out).contains("retained_unmerged"),
        "{}",
        stdout(&out)
    );
    assert!(!lane.exists());
    assert_eq!(
        fx.git_code(
            &fx.main,
            &["show-ref", "--verify", "--quiet", "refs/heads/work-l"]
        ),
        0
    );
    assert_eq!(fx.owner("work-l").as_deref(), Some("astra5c"));
    let status = fx.lane(&fx.main, &["status"]);
    assert!(
        stdout(&status).contains("owner record with no lane: work-l  astra5c"),
        "{}",
        stdout(&status)
    );
}

#[test]
fn a_dirty_lane_is_refused_untracked_files_too() {
    let fx = Fixture::new();
    let lane = fx.make_lane("dirty-l");
    fx.write(&lane, "scratch.txt", "junk\n");
    let out = fx.lane(&fx.main, &["release", "--as", "orch", lane.as_str()]);
    assert_eq!(code(&out), REFUSED, "{}", stderr(&out));
    assert!(lane.join("scratch.txt").exists());
}

#[test]
fn a_lane_with_a_process_in_it_is_refused() {
    let fx = Fixture::new();
    let lane = fx.make_lane("busy-l");
    let child = Command::new("/bin/sleep")
        .arg("60")
        .current_dir(&lane)
        .env_clear()
        .spawn()
        .expect("sleep");
    let _reaped = Reaped(child);
    let out = fx.lane(&fx.main, &["release", "--as", "orch", lane.as_str()]);
    assert_eq!(code(&out), REFUSED, "{}", stderr(&out));
    assert!(stderr(&out).contains("Files are open"), "{}", stderr(&out));
    assert!(lane.is_dir());
}
