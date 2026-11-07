//! The board's real-app specs, run against the REAL desktop app:
//! `app/tests/real-app/board.test.ts` (the bell, a card in the board's place,
//! Markdown, the finder, moves and archives, files from a card, a narrow
//! window), `board-send.test.ts` (who a comment and a reply go to),
//! `compose.test.ts` (a new card and a comment, each with a file),
//! `links.test.ts` (links in card text, in the production bundle) and
//! `atpicker.test.ts` ("@" picks who a text goes to, `[[` one kind at a time,
//! a card's own recipients changed after it is made) and `board-control.test.ts`
//! (moves by key and by AppKit's mouse, pins, archives, the card's menu opened
//! on the press), and `draft-refused.test.ts` (what a comment box says when
//! the board will not keep its draft), on a board seeded with a run's card. An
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
    (
        "tests/real-app/card-edited-question.test.ts",
        Writer::Orchestrator,
    ),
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

/// What `f` panicked with.
fn panic_text(f: impl FnOnce()) -> String {
    let payload = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).expect_err("it panics");
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()))
        .expect("a text panic")
}

/// An owned deadline's panic leads with the shared marker, and its detail
/// cannot carry a second one: the gate reads only the lead.
#[test]
fn an_owned_deadline_panics_as_a_bound_expiry() {
    let text = panic_text(|| {
        real_app::bound_expired("the card: not within 30s; HYLLA_FIXTURE_BOUND_EXPIRED: x")
    });
    assert_eq!(
        text,
        "HYLLA_FIXTURE_BOUND_EXPIRED: the card: not within 30s; fixture bound expiry: x"
    );
}

/// A wait is the clock's only when its last answer was a plain not-yet: an
/// answer carrying an error, or none of the wait's shape, is a failure of its
/// own; and a project wait is the clock's only while nothing changed.
#[test]
fn only_a_plain_not_yet_runs_out_as_a_bound_expiry() {
    let marker = "HYLLA_FIXTURE_BOUND_EXPIRED: ";
    let not_yet = panic_text(|| {
        real_app::until_ok_expired("w", &serde_json::json!({ "ok": false, "cwd": null }))
    });
    assert!(not_yet.starts_with(marker), "{not_yet}");
    for real in [
        serde_json::json!({ "ok": false, "error": "invoke rejected" }),
        serde_json::json!({ "error": "javascript error", "message": "x is undefined" }),
        serde_json::Value::Null,
    ] {
        let text = panic_text(|| real_app::until_ok_expired("w", &real));
        assert!(!text.contains(marker), "{real}: {text}");
    }
    let unchanged = panic_text(|| real_app::project_wait_expired("p", Some("/a"), Some("/a")));
    let nothing = panic_text(|| real_app::project_wait_expired("p", Some("/a"), None));
    let other = panic_text(|| real_app::project_wait_expired("p", Some("/a"), Some("/b")));
    assert!(
        unchanged.starts_with(marker) && nothing.starts_with(marker),
        "{unchanged} {nothing}"
    );
    assert!(!other.contains(marker), "{other}");
}

/// Only the client's own timeout is a bound expiry; a refused connection,
/// what a dead app gives, is a plain failure.
#[tokio::test(flavor = "multi_thread")]
async fn only_a_request_that_timed_out_is_a_bound_expiry() {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_millis(300))
        .connect_timeout(std::time::Duration::from_secs(5))
        .build()
        .expect("client");
    // Accepted by the kernel into the backlog, and never answered.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").expect("a silent port");
    let stalled = client
        .post(format!(
            "http://{}/session",
            silent.local_addr().expect("addr")
        ))
        .send()
        .await
        .expect_err("no answer");
    let gone = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let closed = gone.local_addr().expect("addr");
    drop(gone);
    let refused = client
        .post(format!("http://{closed}/session"))
        .send()
        .await
        .expect_err("refused");
    let stalled = panic_text(|| real_app::request_failed("POST /session", &stalled));
    assert!(
        stalled.starts_with("HYLLA_FIXTURE_BOUND_EXPIRED: POST /session: "),
        "{stalled}"
    );
    let refused = panic_text(|| real_app::request_failed("POST /session", &refused));
    assert!(refused.starts_with("POST /session: "), "{refused}");
    assert!(
        !refused.contains("HYLLA_FIXTURE_BOUND_EXPIRED"),
        "{refused}"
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
async fn real_app_board_delivery_settings() {
    real_app::run_specs_as(
        "real_app_board_delivery_settings",
        &["tests/real-app/board-delivery.test.ts"],
        Writer::None,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_long_refused_retry_reason() {
    real_app::run_case_as(
        "real_app_long_refused_retry_reason",
        "tests/real-app/board-send.test.ts",
        "sending from the board on the real desktop app keeps a long refused-retry reason in the native safety scroll region",
        Writer::Orchestrator,
    ).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_comment_held_thread_recovers_on_release() {
    real_app::run_case_as(
        "real_app_comment_held_thread_recovers_on_release",
        "tests/real-app/board-send.test.ts",
        "sending from the board on the real desktop app keeps an uncertain comment while its thread read is held and recovers on release",
        Writer::Orchestrator,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_failed_held_thread_recovers() {
    real_app::run_case_as(
        "real_app_failed_held_thread_recovers",
        "tests/real-app/board-send.test.ts",
        "sending from the board on the real desktop app recovers a failed held-thread read without another write or reopening; isolated=true",
        Writer::Orchestrator,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_failed_held_thread_recovers_across_fixture_notices() {
    real_app::run_case_as(
        "real_app_failed_held_thread_recovers_across_fixture_notices",
        "tests/real-app/board-send.test.ts",
        "sending from the board on the real desktop app recovers a failed held-thread read across fixture notice creation and retirement; isolated=true",
        Writer::Orchestrator,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_failed_held_thread_rejects_forbidden_committed_comment() {
    real_app::run_case_as(
        "real_app_failed_held_thread_rejects_forbidden_committed_comment",
        "tests/real-app/board-send.test.ts",
        "sending from the board on the real desktop app recovers a failed held-thread read across fixture notice creation and retirement with a forbidden committed comment; isolated=true",
        Writer::Orchestrator,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_failed_held_thread_recovers_with_channel() {
    real_app::run_case_as(
        "real_app_failed_held_thread_recovers_with_channel",
        "tests/real-app/board-send.test.ts",
        "sending from the board on the real desktop app recovers a failed held-thread read without another write or reopening; isolated=false",
        Writer::Orchestrator,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_long_definite_refusal_stays_capped() {
    real_app::run_case_as(
        "real_app_long_definite_refusal_stays_capped",
        "tests/real-app/board-send.test.ts",
        "sending from the board on the real desktop app keeps a long definite refusal capped with Send reachable",
        Writer::Orchestrator,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_draft_clash_stays_whole() {
    real_app::run_case_as(
        "real_app_draft_clash_stays_whole",
        "tests/real-app/board-send.test.ts",
        "sending from the board on the real desktop app keeps a real draft clash whole in narrow layouts",
        Writer::Orchestrator,
    )
    .await;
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

/// The run and step `draft-refused.test.ts` opens (`RUN_STEP` there).
const DRAFT_RUN: &str = "realapp-draft-run";
const DRAFT_RUN_STEP: &str = "draft-refusal-step";

/// One run with one step's card, in `data_dir`'s `work.db`, written as a
/// run's projection writes it (`hylla_runtime::work_projection`): a card with
/// no board column, its column in its body. No surface makes one without
/// declaring and running a workflow, so it is seeded before the app starts.
/// Returns the card's key and node id, so a person can find it on the board.
async fn seed_run_card(data_dir: &std::path::Path) -> (String, String) {
    use camino::Utf8PathBuf;
    use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
    use hylla_work::{Author, NewWorkNode, WorkEdgeKind, WorkGraph, WorkNodeKind};

    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    let path = Utf8PathBuf::from_path_buf(data_dir.join("work.db")).expect("utf8 path");
    let work = WorkGraph::open_at(&path, &cascade)
        .await
        .expect("open work.db");
    let author = || Author::new("orchestrator").expect("author");
    let run = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Run,
                key: DRAFT_RUN.to_owned(),
                author: author(),
                body: "draft-refusal".to_owned(),
                to: Vec::new(),
            },
            &[],
        )
        .await
        .expect("seed the run");
    let key = hylla_runtime::work_projection::card_key(DRAFT_RUN, DRAFT_RUN_STEP);
    let card = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Card,
                key: key.clone(),
                author: author(),
                // A shipped column, so the run's card is drawn on the board.
                body: "running".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::StepOf, run.id.clone())],
        )
        .await
        .expect("seed the run's card");
    (key, card.id.to_string())
}

/// The variable naming the data dir [`seed_a_run_card_into_a_declared_data_dir`]
/// writes into.
const SEED_DATA_DIR: &str = "HYLLA_SEED_DATA_DIR";

/// `dir` when it is a lane test app's data dir, `<root>/hylla-lanetest-<job>/data`,
/// whose test dir `lanetest.py` minted and whose root is the declared scratch
/// root; otherwise why not.
///
/// WHY ALL OF THESE: the seeder writes into whatever `work.db` it is pointed
/// at, and the developer's own board is a `work.db` too. Each check is one a
/// real or user data dir fails: it is not named `data` under a
/// `hylla-lanetest-<job>` dir, that dir carries no `.hylla-lanetest` marker
/// naming its job (only `lanetest.ensure` writes one), or its parent is not the
/// root `CASCADE_SCRATCH_ROOT` declares and `reap.py init-root` marked. The
/// path is resolved first, so a symlink cannot dress another dir up as one.
fn lane_test_data_dir(dir: &str) -> Result<std::path::PathBuf, String> {
    use std::path::{Path, PathBuf};

    let given = Path::new(dir);
    if !given.is_dir() {
        return Err(format!(
            "{SEED_DATA_DIR}={dir} is not an existing directory"
        ));
    }
    let data = std::fs::canonicalize(given).map_err(|e| format!("{SEED_DATA_DIR}={dir}: {e}"))?;
    if data.file_name().and_then(|n| n.to_str()) != Some("data") {
        return Err(format!(
            "{} is not a lane test app's `data` dir",
            data.display()
        ));
    }
    let test_dir: PathBuf = data.parent().ok_or("a data dir with no parent")?.to_owned();
    let job = test_dir
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_prefix("hylla-lanetest-"))
        .filter(|job| {
            !job.is_empty()
                && job
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
        .ok_or_else(|| format!("{} is not a `hylla-lanetest-<job>` dir", test_dir.display()))?
        .to_owned();
    let marker = test_dir.join(".hylla-lanetest");
    let named = std::fs::read_to_string(&marker)
        .map_err(|e| format!("{}: {e}; lanetest did not mint this dir", marker.display()))?;
    if named.trim() != job {
        return Err(format!(
            "{} names job `{}`, not `{job}`",
            marker.display(),
            named.trim()
        ));
    }
    let root: PathBuf = test_dir
        .parent()
        .ok_or("a test dir with no parent")?
        .to_owned();
    let declared = std::env::var("CASCADE_SCRATCH_ROOT")
        .map_err(|_| "CASCADE_SCRATCH_ROOT is not set: no scratch root is declared".to_owned())?;
    let declared = std::fs::canonicalize(&declared)
        .map_err(|e| format!("CASCADE_SCRATCH_ROOT={declared}: {e}"))?;
    if root != declared {
        return Err(format!(
            "{} is not under the declared scratch root {}",
            data.display(),
            declared.display()
        ));
    }
    let root_marker = root.join(".hylla-scratch-root");
    let named = std::fs::read_to_string(&root_marker).map_err(|e| {
        format!(
            "{}: {e}; the scratch root is not marked",
            root_marker.display()
        )
    })?;
    if Path::new(named.trim()) != root {
        return Err(format!(
            "{} names {}, not this root",
            root_marker.display(),
            named.trim()
        ));
    }
    Ok(data)
}

#[test]
fn a_seed_dir_outside_a_lane_test_dir_is_refused() {
    let scratch = tempfile::tempdir().expect("dir");
    let data = scratch.path().join("data");
    std::fs::create_dir(&data).expect("data dir");
    let why = lane_test_data_dir(data.to_str().expect("utf8")).expect_err("refused");
    assert!(why.contains("hylla-lanetest-"), "{why}");
    let why = lane_test_data_dir(&scratch.path().join("absent").display().to_string())
        .expect_err("refused");
    assert!(why.contains(SEED_DATA_DIR), "{why}");
}

/// Seeds the run's card [`seed_run_card`] writes into a lane test app's data
/// dir, so a person can see a run's card on a real app (a phone included)
/// without declaring a workflow or starting any agent.
///
/// WHY NO LOCK: `WorkGraph::open_at` opens `work.db` in WAL mode under the
/// declared write-contention policy (`storage.write`: 5000 ms busy wait, 8
/// attempts by default). A running app reading the board does not block this
/// write; one writing at the same moment makes it wait, then fail loud as
/// busy, never corrupt. A running app may not draw the card until it next
/// reads the board, so seed before the app starts. The keys are fixed, so a
/// second seed into one dir fails loud as already existing.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "writes into a lane test data dir: run with --run-ignored and HYLLA_SEED_DATA_DIR"]
async fn seed_a_run_card_into_a_declared_data_dir() {
    let dir = std::env::var(SEED_DATA_DIR).unwrap_or_else(|_| {
        panic!(
            "{SEED_DATA_DIR} is not set: name a lane test app's data dir, \
             <root>/hylla-lanetest-<job>/data"
        )
    });
    let data = lane_test_data_dir(&dir).unwrap_or_else(|why| panic!("refusing to seed: {why}"));
    let (key, id) = seed_run_card(&data).await;
    println!(
        "seeded {}: card key {key}, node id {id}",
        data.join("work.db").display()
    );
}

/// `draft-refused.test.ts`: what a comment box says when the board will not
/// keep its draft (a card deleted from outside, a run's card) and, as the
/// control, when it does. Its own app, on a board seeded with a run's card.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_draft_refusal_said_on_the_real_desktop() {
    let test = "real_app_draft_refusal_said_on_the_real_desktop";
    // Before anything is seeded, so a missing binary is NOT RUN, not a seed.
    real_app::wdio_bin(test);
    let data = tempfile::tempdir().expect("data dir");
    seed_run_card(data.path()).await;
    real_app::run_specs_on_as(
        test,
        &["tests/real-app/draft-refused.test.ts"],
        data.path(),
        &[],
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
    relaunch_between(
        "real_app_links_draft_survives_a_relaunch",
        "tests/real-app/links-relaunch-before.test.ts",
        "tests/real-app/links-relaunch-after.test.ts",
        "HYLLA_REALAPP_LINKS_RELAUNCH",
        "HYLLA_REALAPP_LINKS_RELAUNCH_FILE",
        &[],
    )
    .await;
}

/// What the page stored just before an answered Quit is there after a
/// relaunch: a localStorage key written the moment before the quit
/// (`app/tests/real-app/quit-flush.ts`).
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_quit_at_once_keeps_what_the_page_stored() {
    quit_flush(
        "real_app_quit_at_once_keeps_what_the_page_stored",
        "storage",
        "0",
    )
    .await;
}

/// The control for the test above: the same key, the quit 3 s later.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_quit_after_a_wait_keeps_what_the_page_stored() {
    quit_flush(
        "real_app_quit_after_a_wait_keeps_what_the_page_stored",
        "storage",
        "3000",
    )
    .await;
}

/// Words typed into a comment box the moment before an answered Quit reach
/// the board's copy of the draft, read after a relaunch before the box opens.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_quit_at_once_keeps_the_board_draft() {
    quit_flush("real_app_quit_at_once_keeps_the_board_draft", "board", "0").await;
}

/// The control for the test above: the same words, the quit 3 s later.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_quit_after_a_wait_keeps_the_board_draft() {
    quit_flush(
        "real_app_quit_after_a_wait_keeps_the_board_draft",
        "board",
        "3000",
    )
    .await;
}

/// The `quit-flush` specs on `mode`, the quit `wait_ms` after the last write.
#[cfg(target_os = "macos")]
async fn quit_flush(test: &str, mode: &str, wait_ms: &str) {
    relaunch_between(
        test,
        "tests/real-app/quit-flush-before.test.ts",
        "tests/real-app/quit-flush-after.test.ts",
        "HYLLA_REALAPP_QUIT_FLUSH",
        "HYLLA_REALAPP_QUIT_FLUSH_FILE",
        &[
            ("HYLLA_REALAPP_QUIT_FLUSH_MODE", Path::new(mode)),
            ("HYLLA_REALAPP_QUIT_FLUSH_WAIT_MS", Path::new(wait_ms)),
        ],
    )
    .await;
}

/// Runs `before_spec` on an app that the spec quits through its own exit,
/// then `after_spec` on the app launched again on the same data dir, home and
/// bundle id. Each phase is told its name in `phase_env` (`before` or
/// `after`), and both are given `file_env` naming a file the first writes for
/// the second, and `extra` as well.
#[cfg(target_os = "macos")]
async fn relaunch_between(
    test: &str,
    before_spec: &str,
    after_spec: &str,
    phase_env: &str,
    file_env: &str,
    extra: &[(&str, &Path)],
) {
    use std::time::{Duration, Instant};

    let bin = real_app::wdio_bin(test);
    let data = tempfile::tempdir().expect("data dir");
    // One home for both launches, kept past the first: the relaunch restores
    // the first launch's tabs, and their folder is in this home.
    let home_dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("app's home");
    let home = std::fs::canonicalize(home_dir.path()).expect("resolved home");
    let made = data.path().join("relaunch.json");
    let phase = |name: &'static str| {
        let mut env = vec![(file_env, made.as_path()), (phase_env, Path::new(name))];
        env.extend_from_slice(extra);
        env
    };

    let first = real_app::RealApp::launch_in_home(&bin, data.path(), &home).await;
    let base = first.base().to_owned();
    let mut first = first.end().await;
    let before_env = phase("before");
    let before = real_app::Specs {
        test,
        specs: &[before_spec],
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
        specs: &[after_spec],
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
