//! The board's real-app specs, run against the REAL desktop app:
//! `app/tests/real-app/board.test.ts` (the bell, a card in the board's place,
//! Markdown, the finder, moves and archives, files from a card, a narrow
//! window), `board-send.test.ts` (who a comment and a reply go to),
//! `compose.test.ts` (a new card and a comment, each with a file),
//! `links.test.ts` (links in card text, in the production bundle) and
//! `atpicker.test.ts` ("@" picks who a text goes to, `[[` one kind at a time,
//! a card's own recipients changed after it is made) and `board-control.test.ts`
//! (moves by key and by AppKit's mouse, pins, archives, the card's menu opened
//! on the press). An
//! orchestrator changes the board beside the person through `hylla serve` on
//! the app's own data dir, with the app binary as the CLI.
//!
//! WHY one app per spec, one after another: vitest runs spec files in
//! parallel, and two specs driving one app's board and windows at once leave
//! each other's cards and forms open, which reads as timeouts; apps side by
//! side would load the machine the same way the gate's other tiers do.
//!
//! Opt-in: it opens a window. `#[ignore]`d, so a default run reports it
//! SKIPPED; asked for with `--run-ignored`, it must run, so a missing binary
//! fails it as NOT RUN. A spec's own SKIP fails it: it saw no app.

mod real_app;

#[cfg(target_os = "macos")]
use std::path::Path;

use real_app::Writer;

/// Each spec, and who besides the person writes on the board it reads.
const SPECS: [(&str, Writer); 7] = [
    ("tests/real-app/board.test.ts", Writer::Orchestrator),
    ("tests/real-app/board-send.test.ts", Writer::Orchestrator),
    ("tests/real-app/compose.test.ts", Writer::None),
    ("tests/real-app/links.test.ts", Writer::Orchestrator),
    ("tests/real-app/atpicker.test.ts", Writer::Orchestrator),
    ("tests/real-app/board-control.test.ts", Writer::Orchestrator),
    ("tests/real-app/board-nesting.test.ts", Writer::Orchestrator),
];

/// Specs never start on a page WebKit counts as hidden: they would fail one
/// after another on popovers that never leave, and say nothing of why.
#[test]
fn a_page_that_is_not_visible_is_refused_before_any_spec() {
    for state in [
        serde_json::json!("hidden"),
        serde_json::json!("prerender"),
        serde_json::Value::Null,
    ] {
        let refusal = real_app::hidden_page_refusal("t", &state).expect("refused");
        assert!(
            refusal.starts_with("t: NOT RUN: the test app's page is not visible"),
            "{refusal}"
        );
        assert!(refusal.contains(&state.to_string()), "{refusal}");
    }
    assert_eq!(
        real_app::hidden_page_refusal("t", &serde_json::json!("visible")),
        None
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_board_specs_pass_against_the_real_desktop() {
    for (spec, writer) in SPECS {
        real_app::run_specs_as(
            "real_app_board_specs_pass_against_the_real_desktop",
            &[spec],
            writer,
        )
        .await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_board_column_readiness_passes_against_the_real_desktop() {
    real_app::run_case_as(
        "real_app_board_column_readiness_passes_against_the_real_desktop",
        "tests/real-app/board-control.test.ts",
        "board control on the real desktop app new cards start on top, newest first",
        Writer::Orchestrator,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_nested_cards_pass_against_the_real_desktop() {
    real_app::run_specs_as(
        "real_app_nested_cards_pass_against_the_real_desktop",
        &["tests/real-app/board-nesting.test.ts"],
        Writer::Orchestrator,
    )
    .await;
}

/// A links regression can run alone without narrowing the gate's board coverage.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_links_pass_against_the_real_desktop() {
    real_app::run_specs_as(
        "real_app_links_pass_against_the_real_desktop",
        &["tests/real-app/links.test.ts"],
        Writer::Orchestrator,
    )
    .await;
}

/// Isolates pagination without accepting a filtered run as full-suite proof.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_links_show_more_passes_against_the_real_desktop() {
    real_app::run_case_as(
        "real_app_links_show_more_passes_against_the_real_desktop",
        "tests/real-app/links.test.ts",
        "links in card text on the real desktop app Show N more loads the next rows and adds them under the first",
        Writer::Orchestrator,
    )
    .await;
}

/// A comment's draft with a picked link survives an app relaunch (DL-576):
/// `links-relaunch-before.test.ts` picks a link into the draft and quits the
/// app as it quits; the app starts again on the same data dir, home and
/// bundle id, and `links-relaunch-after.test.ts` finds the draft whole, picks
/// a second link under a new key, and sends both.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_links_draft_survives_a_relaunch() {
    use std::time::{Duration, Instant};

    let test = "real_app_links_draft_survives_a_relaunch";
    let bin = real_app::wdio_bin(test);
    let data = tempfile::tempdir().expect("data dir");
    // One home for both launches, kept past the first: the relaunch restores
    // the first launch's tabs, and their folder is in this home.
    let home_dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("app's home");
    let home = std::fs::canonicalize(home_dir.path()).expect("resolved home");
    let made = data.path().join("relaunch.json");
    let phase = |name: &'static str| {
        [
            ("HYLLA_REALAPP_LINKS_RELAUNCH_FILE", made.as_path()),
            ("HYLLA_REALAPP_LINKS_RELAUNCH", Path::new(name)),
        ]
    };

    let first = real_app::RealApp::launch_in_home(&bin, data.path(), &home).await;
    let base = first.base().to_owned();
    let mut first = first.end().await;
    let before_env = phase("before");
    let before = real_app::Specs {
        test,
        specs: &["tests/real-app/links-relaunch-before.test.ts"],
        bin: &bin,
        data: data.path(),
        env: &before_env,
        writer: Writer::Orchestrator,
    }
    .run(&base, &home)
    .await;
    // The spec quits the app through its own exit, so the web view keeps
    // what it stored; a kill could lose it.
    let deadline = Instant::now() + Duration::from_secs(30);
    while first.alive() {
        if Instant::now() > deadline {
            first.stop();
            panic!("the app did not quit through its own exit within 30s");
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    before.check();
    assert!(
        made.exists(),
        "the first phase wrote nothing to {}",
        made.display()
    );

    let second = real_app::RealApp::relaunch(&bin, data.path(), first).await;
    let base = second.base().to_owned();
    let mut second = second.end().await;
    let after_env = phase("after");
    let after = real_app::Specs {
        test,
        specs: &["tests/real-app/links-relaunch-after.test.ts"],
        bin: &bin,
        data: data.path(),
        env: &after_env,
        writer: Writer::Orchestrator,
    }
    .run(&base, &home)
    .await;
    let gone = (!second.alive()).then(|| second.exit_report());
    second.stop();
    if let Some(gone) = gone {
        panic!("while the specs ran, {gone}");
    }
    after.check();
}
