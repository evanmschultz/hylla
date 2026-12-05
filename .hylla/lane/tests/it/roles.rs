//! Who may run what: the declared agent type of the name given with `--as` decides, read through
//! the hylla program; the spelling of the name grants nothing, and every doubt about the type
//! refuses. A name that is not a session name is refused.

use crate::common;

use camino::Utf8Path;
use common::{Fixture, REFUSED, agents_report, code, running, stderr, stdout};

/// The words of the refusal for an orch command run by a name of another type.
const ORCH_ONLY: &str = "Only a session whose declared agent type is orch may run lane";

/// Every orch command, run where the rule after the role check refuses it, with the words of that
/// refusal: a caller the role check lets through meets that rule and changes nothing, and any
/// other caller meets the role refusal.
fn orch_commands<'a>(
    fx: &'a Fixture,
    lane: &'a Utf8Path,
    who: &'a str,
) -> Vec<(Vec<&'a str>, &'a Utf8Path, &'static str)> {
    let main = fx.main.as_str();
    vec![
        (
            vec!["cut", "--as", who, "--for", "astra5c", "main"],
            lane,
            "Pick a branch name",
        ),
        (
            vec!["own", "--as", who, "--for", "astra5c", main],
            lane,
            "Commits never go on main",
        ),
        (
            vec!["sync", "--as", who, "--lane", "/nowhere"],
            lane,
            "is not a worktree git lists",
        ),
        (
            vec!["release", "--as", who, main],
            lane,
            "never releases or reuses the main checkout",
        ),
        (
            vec!["prepare", "--as", who, main],
            lane,
            "never writes the main checkout's",
        ),
        (
            vec!["free", "--as", who, main],
            lane,
            "never frees the main checkout's",
        ),
        (
            vec!["land", "--as", who],
            fx.main.as_path(),
            "Commits never go on main",
        ),
        (
            vec!["commit", "--as", who, "--conclude-merge"],
            lane,
            "No merge is in progress",
        ),
    ]
}

#[test]
fn the_declared_type_not_the_spelling_decides_every_orch_command() {
    let fx = Fixture::new();
    let lane = fx.make_lane("feat-a");
    fx.set_owner("feat-a", "astra5c");
    fx.declare(&[
        ("napier", "orch"),
        ("georg", "orch"),
        ("orch9", "builder"),
        ("orch", "researcher"),
        ("astra5c", "builder"),
        ("ana", "verifier"),
        ("hal", "helper"),
    ]);
    let before = fx.git_text(&fx.main, &["for-each-ref"]);
    let cases = [
        ("a non-numeric orch name", "napier", true),
        ("another non-numeric orch name", "georg", true),
        ("an orch-looking name declared a builder", "orch9", false),
        ("the name orch declared a researcher", "orch", false),
        ("a builder", "astra5c", false),
        ("a verifier", "ana", false),
        ("a helper type", "hal", false),
    ];
    for (case, who, allowed) in cases {
        for (args, cwd, after_role) in orch_commands(&fx, &lane, who) {
            let out = fx.lane(cwd, &args);
            let err = stderr(&out);
            assert_eq!(code(&out), REFUSED, "{case} {args:?}: {err}");
            if allowed {
                assert!(err.contains(after_role), "{case} {args:?}: {err}");
                assert!(!err.contains(ORCH_ONLY), "{case} {args:?}: {err}");
            } else {
                assert!(err.contains(ORCH_ONLY), "{case} {args:?}: {err}");
            }
        }
    }
    assert!(lane.is_dir());
    assert_eq!(fx.git_text(&fx.main, &["for-each-ref"]), before);
    assert_eq!(fx.owner("feat-a").as_deref(), Some("astra5c"));
}

#[test]
fn an_orch_with_any_name_manages_lanes() {
    let fx = Fixture::new();
    let lane = fx.make_lane("feat-a");
    fx.declare(&[("napier", "orch")]);
    let own = fx.lane(
        &fx.main,
        &["own", "--as", "napier", "--for", "astra5c", lane.as_str()],
    );
    assert_eq!(code(&own), 0, "{}", stderr(&own));
    assert_eq!(fx.owner("feat-a").as_deref(), Some("astra5c"));
    let sync = fx.lane(
        &fx.main,
        &["sync", "--as", "napier", "--lane", lane.as_str()],
    );
    assert_eq!(code(&sync), 0, "{}\n{}", stdout(&sync), stderr(&sync));
    fx.write(&lane, "a.txt", "changed\n");
    let commit = fx.lane(
        &lane,
        &[
            "commit",
            "--as",
            "napier",
            "-m",
            "fix(lane): an orch commits",
        ],
    );
    assert_eq!(code(&commit), 0, "{}", stderr(&commit));
    assert!(
        fx.hylla_calls().iter().all(|c| c == "--json board agents"),
        "{:?}",
        fx.hylla_calls()
    );
}

#[test]
fn only_a_builder_commits_and_only_in_its_own_lane() {
    let fx = Fixture::new();
    fx.declare(&[
        ("astra5c", "builder"),
        ("orch9", "builder"),
        ("ana", "verifier"),
        ("rhea", "researcher"),
        ("hal", "helper"),
    ]);
    let cases = [
        ("a builder in its own lane", "astra5c", "astra5c", None),
        (
            "a builder named like an orch in its own lane",
            "orch9",
            "orch9",
            None,
        ),
        (
            "a builder in another's lane",
            "astra5c",
            "orion",
            Some("This lane belongs to orion"),
        ),
        (
            "a verifier recorded as owner",
            "ana",
            "ana",
            Some("only a session whose declared agent type is builder commits"),
        ),
        (
            "a researcher recorded as owner",
            "rhea",
            "rhea",
            Some("only a session whose declared agent type is builder commits"),
        ),
        (
            "a helper type recorded as owner",
            "hal",
            "hal",
            Some("only a session whose declared agent type is builder commits"),
        ),
    ];
    for (n, (case, who, owner, refusal)) in cases.into_iter().enumerate() {
        let branch = format!("feat-{n}");
        let lane = fx.make_lane(&branch);
        fx.set_owner(&branch, owner);
        let before = fx.head(&lane);
        fx.write(&lane, "a.txt", "changed\n");
        let out = fx.lane(
            &lane,
            &["commit", "--as", who, "-m", "fix(lane): one change"],
        );
        match refusal {
            None => {
                assert_eq!(code(&out), 0, "{case}: {}", stderr(&out));
                assert_ne!(fx.head(&lane), before, "{case}");
            }
            Some(words) => {
                assert_eq!(code(&out), REFUSED, "{case}: {}", stderr(&out));
                assert!(stderr(&out).contains(words), "{case}: {}", stderr(&out));
                assert_eq!(fx.head(&lane), before, "{case}");
            }
        }
    }
}

/// What a case sets up in its fixture before the runs.
type SetUp = Box<dyn Fn(&Fixture)>;

#[test]
fn every_doubt_about_the_type_refuses() {
    let napier = running("napier", Some(("orch", "living")));
    // Each case with the repair its refusal names: the install for a hylla program that cannot
    // answer, the session's current name for a name the list lacks.
    let install = "scripts/stable-install.sh";
    let current = "pass your session's current board name";
    let cases: [(&str, &str, SetUp); 8] = [
        (
            "an unknown name",
            current,
            Box::new(|fx: &Fixture| fx.declare(&[("georg", "orch")])),
        ),
        (
            // The session holds the name napier-2 now; napier is how it was spelled before.
            "an older spelling of the session's own name",
            current,
            Box::new(|fx: &Fixture| fx.declare(&[("napier-2", "orch")])),
        ),
        (
            "a read that fails",
            install,
            Box::new(|fx: &Fixture| fx.hylla_fails("hylla: settings.db is locked")),
        ),
        (
            "no hylla program",
            install,
            Box::new(|fx: &Fixture| {
                std::fs::remove_file(fx.bin.join("hylla")).expect("remove stub hylla");
                assert_eq!(
                    fx.found("hylla"),
                    None,
                    "no hylla may be on the fixture PATH"
                );
            }),
        ),
        (
            "output that is not the list",
            install,
            Box::new(|fx: &Fixture| fx.agents_json("not json")),
        ),
        ("two records for one name", current, {
            let twice = agents_report(&[napier.clone(), napier.clone()], "null");
            Box::new(move |fx: &Fixture| fx.agents_json(&twice))
        }),
        ("a list that may miss a name and lacks it", current, {
            let unread = agents_report(
                &[running("georg", Some(("orch", "living")))],
                r#""a lock could not be read""#,
            );
            Box::new(move |fx: &Fixture| fx.agents_json(&unread))
        }),
        (
            "a session no agent record holds",
            current,
            Box::new(|fx: &Fixture| {
                fx.agents_json(&agents_report(&[running("napier", None)], "null"));
            }),
        ),
    ];
    for (case, repair, set_up) in cases {
        let fx = Fixture::new();
        let lane = fx.make_lane("feat-a");
        fx.set_owner("feat-a", "napier");
        set_up(&fx);
        let before = fx.head(&lane);
        fx.write(&lane, "a.txt", "changed\n");
        let runs: [Vec<&str>; 3] = [
            vec!["own", "--as", "napier", "--for", "astra5c", lane.as_str()],
            vec!["sync", "--as", "napier", "--lane", lane.as_str()],
            vec!["commit", "--as", "napier", "-m", "fix(lane): one change"],
        ];
        for args in runs {
            let out = fx.lane(&lane, &args);
            let err = stderr(&out);
            assert_eq!(code(&out), REFUSED, "{case} {args:?}: {err}");
            assert!(
                err.contains("declared agent type of napier"),
                "{case} {args:?}: {err}"
            );
            assert!(err.contains(repair), "{case} {args:?}: {err}");
            let other = if repair == install { current } else { install };
            assert!(!err.contains(other), "{case} {args:?}: {err}");
        }
        assert_eq!(fx.owner("feat-a").as_deref(), Some("napier"), "{case}");
        assert_eq!(fx.head(&lane), before, "{case}");
    }
}

/// A hylla program that never answers is stopped after the bound and refuses, naming the
/// install as the repair. The test's bound is 50 ms; the stub would wait 600 s.
#[test]
fn a_hylla_program_that_never_answers_refuses() {
    let fx = Fixture::new();
    let lane = fx.make_lane("feat-a");
    fx.hylla_hangs();
    let started = std::time::Instant::now();
    let out = fx
        .cmd(common::BIN, &lane)
        .env("LANE_TEST_HYLLA_WAIT_MS", "50")
        .args(["sync", "--as", "orch", "--lane", lane.as_str()])
        .output()
        .expect("spawn lane");
    let err = stderr(&out);
    assert_eq!(code(&out), REFUSED, "{err}");
    assert!(err.contains("did not answer in time"), "{err}");
    assert!(err.contains("scripts/stable-install.sh"), "{err}");
    assert!(err.contains("developer"), "{err}");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(60),
        "the tool waited for the stub: {:?}",
        started.elapsed()
    );
}

/// No HYLLA_ variable of the caller reaches the hylla program, so no caller points the read at
/// another store.
#[test]
fn the_read_gets_no_hylla_variable_of_the_caller() {
    let fx = Fixture::new();
    let lane = fx.make_lane("feat-a");
    let out = fx
        .cmd(common::BIN, &lane)
        .env("HYLLA_DATA_DIR", fx.base.join("made-up"))
        .env("HYLLA_STORAGE__DB_PATH", fx.base.join("made-up/db"))
        .args(["sync", "--as", "orch", "--lane", lane.as_str()])
        .output()
        .expect("spawn lane");
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let names = fx.hylla_env();
    assert!(
        names.iter().any(|n| n == "STUB_DIR"),
        "the stub saw no environment: {names:?}"
    );
    let leaked: Vec<_> = names.iter().filter(|n| n.starts_with("HYLLA_")).collect();
    assert!(leaked.is_empty(), "{leaked:?}");
}

#[test]
fn one_unreadable_lock_does_not_block_a_listed_name() {
    let fx = Fixture::new();
    let lane = fx.make_lane("feat-a");
    fx.agents_json(&agents_report(
        &[
            running("napier", Some(("orch", "living"))),
            running("astra5c", Some(("builder", "living"))),
        ],
        r#""a lock could not be read""#,
    ));
    let out = fx.lane(
        &lane,
        &["own", "--as", "napier", "--for", "astra5c", lane.as_str()],
    );
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(fx.owner("feat-a").as_deref(), Some("astra5c"));
}

#[test]
fn status_asks_no_type() {
    let fx = Fixture::new();
    let out = fx.lane(&fx.main, &["status"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert!(fx.hylla_calls().is_empty(), "{:?}", fx.hylla_calls());
}

#[test]
fn a_name_that_is_not_a_session_name_is_refused() {
    let fx = Fixture::new();
    for name in ["", "Orch", "orch 2", "--x"] {
        let out = fx.lane(&fx.main, &["sync", &format!("--as={name}")]);
        assert_eq!(code(&out), REFUSED, "{name:?}: {}", stderr(&out));
    }
    assert!(fx.hylla_calls().is_empty(), "{:?}", fx.hylla_calls());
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
