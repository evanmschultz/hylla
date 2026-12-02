//! Only an orch runs cut, own, sync, release and prepare; a name that is not a session name is refused.

use crate::common;

use common::{Fixture, REFUSED, code, stderr};

#[test]
fn a_builder_is_refused_every_orch_command() {
    let fx = Fixture::new();
    let lane = fx.make_lane("feat-a");
    fx.set_owner("feat-a", "astra5c");
    let before = fx.git_text(&fx.main, &["for-each-ref"]);
    for who in ["astra5c", "orchx", "verifier"] {
        let p = lane.as_str();
        let runs: [Vec<&str>; 6] = [
            vec!["cut", "--as", who, "--for", who, "new-b"],
            vec!["cut", "--as", who, "--for", who, "new-b", "--slot", p],
            vec!["own", "--as", who, "--for", who, p],
            vec!["sync", "--as", who, "--all"],
            vec!["release", "--as", who, p],
            vec!["prepare", "--as", who, p],
        ];
        for args in runs {
            let out = fx.lane(&lane, &args);
            assert_eq!(code(&out), REFUSED, "{args:?}: {}", stderr(&out));
            assert!(stderr(&out).contains("Only an orch"), "{}", stderr(&out));
        }
    }
    assert!(lane.is_dir());
    assert_eq!(fx.git_text(&fx.main, &["for-each-ref"]), before);
    assert!(fx.wt_calls().is_empty(), "{:?}", fx.wt_calls());
}

#[test]
fn a_name_that_is_not_a_session_name_is_refused() {
    let fx = Fixture::new();
    for name in ["", "Orch", "orch 2", "--x"] {
        let out = fx.lane(&fx.main, &["sync", &format!("--as={name}")]);
        assert_eq!(code(&out), REFUSED, "{name:?}: {}", stderr(&out));
    }
}

#[test]
fn outside_a_worktree_lane_refuses() {
    let fx = Fixture::new();
    let out = fx.lane(&fx.base, &["status"]);
    assert_eq!(code(&out), REFUSED, "{}", stderr(&out));
    assert!(
        stderr(&out).contains("inside a worktree"),
        "{}",
        stderr(&out)
    );
}
