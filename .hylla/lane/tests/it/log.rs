//! Every `lane` call that parses appends one JSON line to the main checkout's log.

use crate::common;

use std::fs;

use camino::Utf8Path;
use common::{Fixture, REFUSED, code, stderr};

/// Every line of every day file, in file order then line order.
fn lines(main: &Utf8Path) -> Vec<String> {
    let dir = main.join(".hylla/logs/lane");
    let Ok(read) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut files: Vec<_> = read.map(|e| e.expect("entry").path()).collect();
    files.sort();
    files
        .iter()
        .flat_map(|f| {
            fs::read_to_string(f)
                .expect("read")
                .lines()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect()
}

fn json(line: &str) -> serde_json::Value {
    serde_json::from_str(line).unwrap_or_else(|e| panic!("{line}: {e}"))
}

#[test]
fn every_call_appends_one_json_line() {
    let fx = Fixture::new();
    let lane = fx.make_lane("feat-a");
    fx.set_owner("feat-a", "astra5c");
    assert_eq!(code(&fx.lane(&lane, &["status"])), 0);
    fx.write(&lane, "a.txt", "changed\n");
    let made = fx.lane(
        &lane,
        &["commit", "--as", "astra5c", "-m", "fix(lane): logged"],
    );
    assert_eq!(code(&made), 0, "{}", stderr(&made));
    fx.write(&fx.main, "a.txt", "changed\n");
    let refused = fx.lane(&fx.main, &["commit", "--as", "orch", "-m", "fix: x"]);
    assert_eq!(code(&refused), REFUSED);

    let got: Vec<_> = lines(&fx.main).iter().map(|l| json(l)).collect();
    assert_eq!(got.len(), 3, "{got:?}");
    for line in &got {
        assert_eq!(line["schema"], 1);
        let at = line["at"].as_str().expect("at");
        assert!(at.len() == 20 && at.ends_with('Z'), "{at}");
        assert!(line["ms"].is_u64(), "{line}");
    }
    let (status, commit, onmain) = (&got[0], &got[1], &got[2]);
    assert_eq!(status["command"], "status");
    assert_eq!(status["as"], serde_json::Value::Null);
    assert_eq!(status["result"], "done");
    assert_eq!(status["lane"], lane.as_str());
    assert_eq!(status["branch"], "feat-a");

    assert_eq!(commit["command"], "commit");
    assert_eq!(commit["as"], "astra5c");
    assert_eq!(commit["result"], "done");
    assert_eq!(commit["commit"], fx.head(&lane).as_str());
    assert_eq!(commit["refusal"], serde_json::Value::Null);

    assert_eq!(onmain["command"], "commit");
    assert_eq!(onmain["as"], "orch");
    assert_eq!(onmain["result"], "refused");
    assert_eq!(onmain["lane"], fx.main.as_str());
    assert_eq!(onmain["branch"], "main");
    assert_eq!(onmain["refusal"]["kind"], "OnMain");
    let sentence = onmain["refusal"]["sentence"].as_str().expect("sentence");
    assert!(stderr(&refused).contains(sentence), "{sentence}");
    assert_eq!(onmain["commit"], serde_json::Value::Null);
}

#[test]
fn a_usage_error_writes_no_line() {
    let fx = Fixture::new();
    let lane = fx.make_lane("feat-a");
    let out = fx.lane(&lane, &["commit", "-m", "fix: no name"]);
    assert_eq!(code(&out), 2, "{}", stderr(&out));
    assert!(lines(&fx.main).is_empty());
    assert!(!fx.main.join(".hylla/logs").exists());
}

#[test]
fn an_unwritable_log_warns_and_keeps_the_result() {
    let fx = Fixture::new();
    let lane = fx.make_lane("feat-a");
    fx.set_owner("feat-a", "astra5c");
    fx.write(&fx.main, ".hylla/logs/lane", "a plain file, not a folder\n");
    let before = fx.head(&lane);
    fx.write(&lane, "a.txt", "changed\n");
    let out = fx.lane(
        &lane,
        &["commit", "--as", "astra5c", "-m", "fix(lane): kept"],
    );
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_ne!(fx.head(&lane), before);
    let warned = stderr(&out).matches("lane: log not written:").count();
    assert_eq!(warned, 1, "{}", stderr(&out));
}

#[test]
fn parallel_calls_never_tear_a_line() {
    let fx = Fixture::new();
    let lane = fx.make_lane("feat-a");
    let children: Vec<_> = (0..8)
        .map(|_| {
            fx.cmd(common::BIN, &lane)
                .arg("status")
                .stdout(std::process::Stdio::null())
                .spawn()
                .expect("spawn")
        })
        .collect();
    for mut child in children {
        assert!(child.wait().expect("wait").success());
    }
    let got = lines(&fx.main);
    assert_eq!(got.len(), 8, "{got:?}");
    for line in &got {
        assert_eq!(json(line)["command"], "status");
    }
}
