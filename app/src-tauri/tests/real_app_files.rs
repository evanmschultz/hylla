//! The real-app tier's file and attachment specs, run against the REAL desktop
//! app: `app/tests/real-app/explorer.test.ts`, `attachments.test.ts` and
//! `markup.test.ts`. They hold the front end's boundary fakes (`FakeDisk`,
//! `FakeAttachments`, `FakeMarkupDesktop`) to the real commands, call for
//! call, and drive a mouse drag through AppKit. `terminals.test.ts` drives the
//! terminal sessions in Settings and the palette's reset on the real app's
//! own terminal service.
//!
//! WHY a Rust test runs vitest: the fakes are only honest while something
//! compares them with the app, and a comparison no gate runs compares nothing.
//! This crate's nextest run is what the gate runs, and here the app starts in
//! the background on a throwaway home and data dir and is stopped after
//! (`background::launch`).
//!
//! Opt-in: it opens a window. `#[ignore]`d, so a default run reports it
//! SKIPPED; asked for with `--run-ignored`, it must run, so a missing binary
//! fails it as NOT RUN. The specs' own SKIP counts as a failure here: a spec
//! that did not run proved nothing.

mod real_app;

use std::process::Command;
use std::time::{Duration, Instant};

use real_app::{wdio_bin, RealApp};

/// The specs this test runs, relative to `app/`.
const SPECS: [&str; 4] = [
    "tests/real-app/explorer.test.ts",
    "tests/real-app/attachments.test.ts",
    "tests/real-app/markup.test.ts",
    "tests/real-app/terminals.test.ts",
];

/// Where the specs write the screenshots they take, when set. Read them.
const SHOT_DIR_ENV: &str = "HYLLA_REALAPP_SHOT_DIR";

/// Longer than every spec's own timeouts together; a run past it is stuck.
const RUN_LIMIT: Duration = Duration::from_secs(900);

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_files_specs_pass_against_the_real_desktop() {
    let bin = wdio_bin("real_app_files_specs_pass_against_the_real_desktop");
    let data = tempfile::tempdir().expect("data dir");
    let app = RealApp::launch(&bin, data.path()).await;
    let base = app.base().to_owned();
    // The folder the app opens its file list on, inside its own home.
    let workspace = app.app.home().join("workspace");
    // The specs open a session of their own.
    let mut running = app.end().await;

    let app_dir = real_app::manifest_dir()
        .parent()
        .expect("app/src-tauri has a parent")
        .to_path_buf();
    let vitest = app_dir.join("node_modules/.bin/vitest");
    assert!(
        vitest.exists(),
        "NOT RUN: {} is missing; run `pnpm install --frozen-lockfile` in app/",
        vitest.display()
    );
    let report = data.path().join("vitest.json");
    let mut command = Command::new(&vitest);
    command
        .current_dir(&app_dir)
        .arg("run")
        .args(SPECS)
        // A stray `.only` would narrow the run to itself.
        .arg("--allowOnly=false")
        .args(["--reporter=default", "--reporter=json"])
        .arg(format!("--outputFile.json={}", report.display()))
        .env("HYLLA_REALAPP_WEBDRIVER", &base)
        .env("HYLLA_REALAPP_HOME", &workspace)
        .env_remove("HYLLA_REALAPP_SHOTS");
    if let Ok(shots) = std::env::var(SHOT_DIR_ENV) {
        command.env("HYLLA_REALAPP_SHOTS", shots);
    }
    let mut child = command.spawn().expect("start vitest");
    let deadline = Instant::now() + RUN_LIMIT;
    let status = loop {
        if let Some(status) = child.try_wait().expect("vitest status") {
            break status;
        }
        if Instant::now() > deadline {
            // Best effort: the run has already failed, and the drop of the
            // app stops what it was driving.
            let _ = child.kill();
            panic!("vitest ran past {RUN_LIMIT:?}; stopped");
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    };
    running.stop();

    let text = std::fs::read_to_string(&report)
        .unwrap_or_else(|e| panic!("no vitest report at {}: {e}", report.display()));
    let summary: serde_json::Value = serde_json::from_str(&text).expect("vitest report json");
    let count = |key: &str| summary[key].as_u64().unwrap_or(u64::MAX);
    let (total, passed) = (count("numTotalTests"), count("numPassedTests"));
    println!(
        "real-app files tier: {passed} of {total} passed, {} failed, {} skipped",
        count("numFailedTests"),
        count("numPendingTests")
    );
    assert!(status.success(), "vitest exited {status}");
    // Every spec ran: a skip here is a spec that saw no app.
    assert!(
        total > 0 && passed == total,
        "{passed} of {total} passed; every one must run and pass"
    );
    for spec in SPECS {
        assert!(
            summary["testResults"].as_array().is_some_and(|files| files
                .iter()
                .any(|f| f["name"].as_str().is_some_and(|n| n.ends_with(spec)))),
            "{spec} did not run"
        );
    }
}
