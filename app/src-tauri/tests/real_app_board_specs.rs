//! The board's real-app specs, run against the REAL desktop app:
//! `app/tests/real-app/board.test.ts` (the bell, a card in the board's place,
//! Markdown, the finder, moves and archives, files from a card, a narrow
//! window), `board-send.test.ts` (who a comment and a reply go to),
//! `compose.test.ts` (a new card and a comment, each with a file),
//! `links.test.ts` (links in card text, in the production bundle),
//! `atpicker.test.ts` ("@" picks who a text goes to, `[[` one kind at a time,
//! a card's own recipients changed after it is made), `board-control.test.ts`
//! (moves by key and by AppKit's mouse, pins, archives, the card's menu opened
//! on the press), `drafts.test.ts` (a draft for no one, written on with the
//! card's text editor, then sent), `card-edited-question.test.ts`,
//! `board-nesting.test.ts`, `notice-read-sync.test.ts` and
//! `narrow-board.test.ts` (a window narrowed just after a wider one gave a
//! sidebar back keeps the board open). `draft-refused.test.ts` checks what a
//! comment box says when the board will not keep its draft, on a board seeded
//! with a run's card. An orchestrator changes the board beside the person
//! through `hylla serve` on the app's own data dir, with the app binary as the CLI.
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
mod run_card;

use std::path::Path;

use real_app::Writer;
use run_card::seed_run_card;

/// Each spec, and who besides the person writes on the board it reads.
const SPECS: [(&str, Writer); 12] = [
    ("tests/real-app/board.test.ts", Writer::Orchestrator),
    ("tests/real-app/board-send.test.ts", Writer::Orchestrator),
    ("tests/real-app/compose.test.ts", Writer::None),
    ("tests/real-app/drafts.test.ts", Writer::Orchestrator),
    ("tests/real-app/links.test.ts", Writer::Orchestrator),
    ("tests/real-app/atpicker.test.ts", Writer::Orchestrator),
    ("tests/real-app/board-control.test.ts", Writer::Orchestrator),
    ("tests/real-app/board-kinds.test.ts", Writer::Orchestrator),
    ("tests/real-app/board-nesting.test.ts", Writer::Orchestrator),
    ("tests/real-app/narrow-board.test.ts", Writer::None),
    (
        "tests/real-app/card-edited-question.test.ts",
        Writer::Orchestrator,
    ),
    ("tests/real-app/notice-read-sync.test.ts", Writer::None),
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
    let test = "real_app_board_specs_pass_against_the_real_desktop";
    let _workspace = real_app::WorkspaceGuard::begin(test);
    // Before anything is seeded, so a missing binary is NOT RUN, not a seed.
    real_app::wdio_bin(test);
    for (spec, writer) in SPECS {
        let data = tempfile::tempdir().expect("data dir");
        declare_quick_board_sync(data.path()).await;
        real_app::run_specs_on_as(test, &[spec], data.path(), &[], writer).await;
    }
}

/// The composer needs its fixture-making cases without unrelated board specs.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_compose_passes_against_the_real_desktop() {
    real_app::run_specs_as(
        "real_app_compose_passes_against_the_real_desktop",
        &["tests/real-app/compose.test.ts"],
        Writer::None,
    )
    .await;
}

/// Draft regressions can run alone without narrowing the gate's board coverage.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_drafts() {
    real_app::run_specs_as(
        "real_app_drafts",
        &["tests/real-app/drafts.test.ts"],
        Writer::Orchestrator,
    )
    .await;
}

/// How often these specs' board asks whether it moved, in milliseconds.
const QUICK_MARK_POLL_MS: u64 = 100;

/// Declares, before the app opens `data`, a board that asks whether it moved
/// every [`QUICK_MARK_POLL_MS`]: a write beside the person shows only on the
/// next ask, so the shipped cadence would make every such step wait for it.
/// Set through the settings crate's own typed setter, on the shipped row with
/// only that field changed; the app reads it once, at its first board read.
async fn declare_quick_board_sync(data: &Path) {
    let path = camino::Utf8PathBuf::from_path_buf(data.join("settings.db"))
        .unwrap_or_else(|p| panic!("settings.db path is not UTF-8: {}", p.display()));
    let settings = hylla_settings::SettingsDb::open(&path)
        .await
        .expect("settings.db");
    let mut sync = hylla_settings::shipped_board_sync().expect("shipped board.sync");
    sync.mark_poll_ms = std::num::NonZeroU64::new(QUICK_MARK_POLL_MS).expect("above 0");
    settings
        .board_sync_set(&sync)
        .await
        .expect("declare board.sync");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_details_fold_control() {
    real_app::run_case_as(
        "real_app_details_fold_control",
        "tests/real-app/board.test.ts",
        "the board on the real desktop app opens and closes a card's Details from its word and from the room between",
        Writer::Orchestrator,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_board_delivery_settings() {
    let _workspace = real_app::WorkspaceGuard::begin("real_app_board_delivery_settings");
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
    let _workspace = real_app::WorkspaceGuard::begin("real_app_long_refused_retry_reason");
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
    let _workspace =
        real_app::WorkspaceGuard::begin("real_app_comment_held_thread_recovers_on_release");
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
    let _workspace = real_app::WorkspaceGuard::begin("real_app_failed_held_thread_recovers");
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
    let _workspace = real_app::WorkspaceGuard::begin(
        "real_app_failed_held_thread_recovers_across_fixture_notices",
    );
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
    let _workspace = real_app::WorkspaceGuard::begin(
        "real_app_failed_held_thread_rejects_forbidden_committed_comment",
    );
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
    let _workspace =
        real_app::WorkspaceGuard::begin("real_app_failed_held_thread_recovers_with_channel");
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
    let _workspace = real_app::WorkspaceGuard::begin("real_app_long_definite_refusal_stays_capped");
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
    let _workspace = real_app::WorkspaceGuard::begin("real_app_draft_clash_stays_whole");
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
    let _workspace = real_app::WorkspaceGuard::begin(
        "real_app_board_column_readiness_passes_against_the_real_desktop",
    );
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
async fn real_app_declared_kinds_are_readable() {
    real_app::run_specs_as(
        "real_app_declared_kinds_are_readable",
        &["tests/real-app/board-kinds.test.ts"],
        Writer::Orchestrator,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_mentions_pass_against_the_real_desktop() {
    real_app::run_specs_as(
        "real_app_mentions_pass_against_the_real_desktop",
        &["tests/real-app/atpicker.test.ts"],
        Writer::Orchestrator,
    )
    .await;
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
    let _workspace =
        real_app::WorkspaceGuard::begin("real_app_links_pass_against_the_real_desktop");
    real_app::run_specs_as(
        "real_app_links_pass_against_the_real_desktop",
        &["tests/real-app/links.test.ts"],
        Writer::Orchestrator,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_column_approval_link_passes_against_the_real_desktop() {
    real_app::run_case_as(
        "real_app_column_approval_link_passes_against_the_real_desktop",
        "tests/real-app/links.test.ts",
        "links in card text on the real desktop app a column change note links to the approving answer",
        Writer::Orchestrator,
    )
    .await;
}

/// Isolates pagination without accepting a filtered run as full-suite proof.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_links_show_more_passes_against_the_real_desktop() {
    let _workspace =
        real_app::WorkspaceGuard::begin("real_app_links_show_more_passes_against_the_real_desktop");
    real_app::run_case_as(
        "real_app_links_show_more_passes_against_the_real_desktop",
        "tests/real-app/links.test.ts",
        "links in card text on the real desktop app Show N more loads the next rows and adds them under the first",
        Writer::Orchestrator,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_missing_card_link_stays_readable_and_live_link_opens() {
    use futures_util::TryStreamExt;
    use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
    use hylla_model::{ArtifactRef, ChangeSet, EdgeQuery, Scope, Snapshot};
    use hylla_work::{
        Author, DeclaredColumns, EntryMeta, ItemLinks, NewCard, NewLink, NewLinkTarget,
        NewWorkNode, WorkEdgeKind, WorkGraph, WorkNodeKind,
    };

    let test = "real_app_missing_card_link_stays_readable_and_live_link_opens";
    let bin = real_app::wdio_bin(test);
    let data = tempfile::tempdir().expect("disposable board data");
    let mut declaration = Cascade::new();
    declaration.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage defaults"));
    declaration.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("work defaults"));
    let path =
        camino::Utf8PathBuf::from_path_buf(data.path().join("work.db")).expect("owned board path");
    let work = WorkGraph::open_at(&path, &declaration)
        .await
        .expect("fixture board");
    let columns = DeclaredColumns::new(["backlog"]).expect("columns");
    let mut cards = Vec::new();
    for (key, title) in [
        ("missing-link-source", "Missing link source"),
        ("missing-link-doomed", "Deleted target"),
        ("missing-link-live", "Live link target"),
    ] {
        cards.push(
            work.create_card(
                NewCard {
                    key: key.into(),
                    author: Author::new("developer").expect("author"),
                    title: title.into(),
                    column: "backlog".into(),
                    body: String::new(),
                    to: Vec::new(),
                },
                &columns,
            )
            .await
            .expect("fixture card"),
        );
    }
    let source = &cards[0];
    let doomed = &cards[1];
    let live = &cards[2];
    let (comment, _) = work
        .entry_with_links(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "missing-link-comment".into(),
                author: Author::new("developer").expect("author"),
                body: "Read [the deleted target](./ref/gone) and [the live target](./ref/here)."
                    .into(),
                to: Vec::new(),
            },
            &source.id,
            Vec::new(),
            EntryMeta {
                notify: Some(false),
                ..EntryMeta::default()
            },
            ItemLinks {
                names: hylla_settings::BoardNames::default(),
                links: vec![
                    NewLink {
                        key: "gone".into(),
                        target: NewLinkTarget::Card(doomed.id.clone()),
                    },
                    NewLink {
                        key: "here".into(),
                        target: NewLinkTarget::Card(live.id.clone()),
                    },
                ],
            },
        )
        .await
        .expect("links accepted while both targets exist");

    // Retire only this disposable fixture's reference, so deletion preserves the stored link text.
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("scope"));
    let storage = work.storage();
    let mark = storage.high_water(&scope).await.expect("mark");
    let at = Snapshot::committed(mark.value() / Snapshot::SCALE + 1).expect("next snapshot");
    let mut edges: Vec<hylla_model::Edge> = storage
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            to: Some(doomed.id.clone()),
            kinds: vec![WorkEdgeKind::RefersTo.as_str().into()],
            ..EdgeQuery::default()
        })
        .try_collect()
        .await
        .expect("fixture references");
    assert_eq!(
        edges.len(),
        1,
        "one disposable reference to the doomed target"
    );
    for edge in &mut edges {
        edge.version = edge.version.close(at).expect("close fixture reference");
    }
    storage
        .apply(ChangeSet {
            scope,
            nodes: vec![],
            edges,
            evict_file_paths: vec![],
        })
        .await
        .expect("retire fixture reference");
    work.delete_card(doomed)
        .await
        .expect("delete disposable target");
    assert!(matches!(
        work.node(&doomed.id).await,
        Err(hylla_work::WorkError::Storage(
            hylla_storage::StorageError::NodeNotFound { .. }
        ))
    ));
    let source_id = source.id.to_string();
    let doomed_id = doomed.id.to_string();
    let live_id = live.id.to_string();
    let comment_id = comment.id.to_string();
    drop(work);

    let app = real_app::RealApp::launch(&bin, data.path()).await;
    let base = app.base().to_owned();
    let mut running = app.end().await;
    let env = [
        (
            "HYLLA_MISSING_LINK_SOURCE",
            std::path::Path::new(&source_id),
        ),
        (
            "HYLLA_MISSING_LINK_DOOMED",
            std::path::Path::new(&doomed_id),
        ),
        ("HYLLA_MISSING_LINK_LIVE", std::path::Path::new(&live_id)),
        (
            "HYLLA_MISSING_LINK_COMMENT",
            std::path::Path::new(&comment_id),
        ),
    ];
    let ran = real_app::Specs {
        test,
        specs: &["tests/real-app/missing-card-link.test.ts"],
        bin: &bin,
        data: data.path(),
        env: &env,
        writer: Writer::None,
    }
    .run(&base, running.home())
    .await;
    let gone = (!running.alive()).then(|| running.exit_report());
    running.stop();
    if let Some(gone) = gone {
        panic!("while the missing-link spec ran, {gone}");
    }
    ran.check();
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
    let _workspace = real_app::WorkspaceGuard::begin("real_app_links_draft_survives_a_relaunch");
    relaunch_between(
        "real_app_links_draft_survives_a_relaunch",
        "tests/real-app/links-relaunch-before.test.ts",
        "tests/real-app/links-relaunch-after.test.ts",
        "HYLLA_REALAPP_LINKS_RELAUNCH",
        "HYLLA_REALAPP_LINKS_RELAUNCH_FILE",
        &[],
        Ending::OwnExit,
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
    let _workspace =
        real_app::WorkspaceGuard::begin("real_app_quit_at_once_keeps_what_the_page_stored");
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
    let _workspace =
        real_app::WorkspaceGuard::begin("real_app_quit_after_a_wait_keeps_what_the_page_stored");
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
    let _workspace = real_app::WorkspaceGuard::begin("real_app_quit_at_once_keeps_the_board_draft");
    quit_flush("real_app_quit_at_once_keeps_the_board_draft", "board", "0").await;
}

/// The control for the test above: the same words, the quit 3 s later.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_quit_after_a_wait_keeps_the_board_draft() {
    let _workspace =
        real_app::WorkspaceGuard::begin("real_app_quit_after_a_wait_keeps_the_board_draft");
    quit_flush(
        "real_app_quit_after_a_wait_keeps_the_board_draft",
        "board",
        "3000",
    )
    .await;
}

/// Many localStorage writes in a row, the last just before an answered Quit,
/// are all there after a relaunch, each as its last write left it.
///
/// This measures WebKit's own localStorage flush, which drafts no longer rely
/// on: they are kept in the recovery store, proven by
/// `real_app_quit_at_once_keeps_a_draft_box_on_this_device`. Declared skip:
/// turn back on and fix once the feature is built; card
/// quitflush-webkit-localstorage-flush-2026-11-09. The real-app tier runs
/// ignored tests on purpose, so `GATE_REALAPP_FILTER` in
/// `docs/constitution/gate.md` leaves it out by name as well.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "turn back on and fix once the feature is built; card quitflush-webkit-localstorage-flush-2026-11-09"]
async fn real_app_quit_at_once_keeps_a_burst_of_stored_writes() {
    quit_flush(
        "real_app_quit_at_once_keeps_a_burst_of_stored_writes",
        "burst",
        "0",
    )
    .await;
}

/// The control for the test above: the same burst, the quit 3 s later.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_quit_after_a_wait_keeps_a_burst_of_stored_writes() {
    quit_flush(
        "real_app_quit_after_a_wait_keeps_a_burst_of_stored_writes",
        "burst",
        "3000",
    )
    .await;
}

/// Words typed into a comment box are on this device after an answered Quit
/// pressed in the same script as the last of them, and the relaunched box
/// shows them. Each recovery-store write is held at the page's IPC
/// (`holdRecoveryWrites` in `app/tests/real-app/quit-flush.ts`), so a quit
/// that ends the app before the store answers loses the last words.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_quit_at_once_keeps_a_draft_box_on_this_device() {
    quit_flush(
        "real_app_quit_at_once_keeps_a_draft_box_on_this_device",
        "device",
        "0",
    )
    .await;
}

/// A board the page cannot reach: "Quit Hylla?" says which draft it did not
/// save and why, the app stays open until "Quit anyway", and the words are
/// on this device after a relaunch.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_quit_says_a_draft_an_unreachable_board_did_not_take() {
    quit_flush(
        "real_app_quit_says_a_draft_an_unreachable_board_did_not_take",
        "offline",
        "0",
    )
    .await;
}

/// A save the board took whose answer never came back: the quit says it had
/// no answer, never that the words are saved, and the relaunched box takes
/// the landed words for its own, with no clash.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_quit_says_a_draft_whose_save_was_never_answered() {
    quit_flush(
        "real_app_quit_says_a_draft_whose_save_was_never_answered",
        "lost",
        "0",
    )
    .await;
}

/// Another device saved newer words first: the quit never writes over them,
/// says so, and the relaunched box shows both.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_quit_never_writes_over_another_devices_draft() {
    quit_flush(
        "real_app_quit_never_writes_over_another_devices_draft",
        "newer",
        "0",
    )
    .await;
}

/// The data folder moved away while the app runs, so settings.db and work.db
/// refuse every write: Quit says the layout and the draft were not saved,
/// and "Quit anyway" ends the app.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_quit_still_quits_when_its_data_cannot_be_written() {
    quit_flush(
        "real_app_quit_still_quits_when_its_data_cannot_be_written",
        "readonly",
        "0",
    )
    .await;
}

/// Draft boxes typed into while the board cannot take their words, the page
/// then busy writing 400 keys of its own, the app quit at once: after a
/// relaunch every box holds its own words and link, at one generation.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_quit_at_once_keeps_every_draft_box_through_a_busy_page() {
    quit_flush(
        "real_app_quit_at_once_keeps_every_draft_box_through_a_busy_page",
        "drafts-burst",
        "0",
    )
    .await;
}

/// Draft boxes as above, then in one script the page's own 400 keys written
/// three times over, the open box's last words typed, and the quit at once:
/// the raw burst's shape, a box's own write the last before the quit.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_quit_at_once_keeps_a_box_typed_into_last() {
    quit_flush(
        "real_app_quit_at_once_keeps_a_box_typed_into_last",
        "drafts-last",
        "0",
    )
    .await;
}

/// [`real_app_quit_at_once_keeps_a_box_typed_into_last`] with the page's own
/// keys written once: how far the loss reaches with less written before it.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_quit_at_once_keeps_a_box_typed_into_last_after_one_burst() {
    quit_flush(
        "real_app_quit_at_once_keeps_a_box_typed_into_last_after_one_burst",
        "drafts-last-1",
        "0",
    )
    .await;
}

/// The same with nothing written before the box's last words but the boxes
/// themselves: the loss with no burst made by the test.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_quit_at_once_keeps_a_box_typed_into_last_with_no_burst() {
    quit_flush(
        "real_app_quit_at_once_keeps_a_box_typed_into_last_with_no_burst",
        "drafts-last-0",
        "0",
    )
    .await;
}

/// [`real_app_quit_at_once_keeps_a_box_typed_into_last`], but the app is
/// killed (SIGKILL) at once after the last words instead of quitting: whether
/// the loss is in the graceful quit's path or in any end of the app.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_killed_at_once_keeps_a_box_typed_into_last() {
    quit_flush_ending(
        "real_app_killed_at_once_keeps_a_box_typed_into_last",
        "drafts-last-kill",
        "0",
        Ending::Kill,
    )
    .await;
}

/// The control for the test above: the same boxes, no burst.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_quit_at_once_keeps_every_draft_box_with_no_burst() {
    quit_flush(
        "real_app_quit_at_once_keeps_every_draft_box_with_no_burst",
        "drafts-quiet",
        "0",
    )
    .await;
}

/// Draft boxes typed into, then the app killed (SIGKILL, no handler runs)
/// once each box says its words are kept on this device: after a relaunch
/// every box holds them.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_killed_app_keeps_every_draft_box_it_said_was_kept() {
    quit_flush_ending(
        "real_app_killed_app_keeps_every_draft_box_it_said_was_kept",
        "drafts-kill",
        "0",
        Ending::Kill,
    )
    .await;
}

/// How the first launch of a relaunch proof ends.
#[cfg(target_os = "macos")]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ending {
    /// The spec quits the app through its own exit.
    OwnExit,
    /// The harness kills the app once the spec has returned.
    Kill,
}

/// Logs every WebKit helper process on the machine (pid, parent, age,
/// command), to read whether the storage process outlives a killed app. Read
/// only: nothing here signals any of them, since which app each serves cannot
/// be told from this list, and the person's own apps run on this machine.
#[cfg(target_os = "macos")]
fn webkit_processes(when: &str) {
    let out = std::process::Command::new("ps")
        .args(["-axo", "pid=,ppid=,etime=,comm="])
        .output()
        .expect("ps");
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        if line.contains("com.apple.WebKit.") {
            println!("QUIT_FLUSH_WEBKIT {when}: {}", line.trim());
        }
    }
}

/// The `quit-flush` specs on `mode`, the quit `wait_ms` after the last write.
#[cfg(target_os = "macos")]
async fn quit_flush(test: &str, mode: &str, wait_ms: &str) {
    quit_flush_ending(test, mode, wait_ms, Ending::OwnExit).await;
}

/// [`quit_flush`], the first launch ending as `ending` says.
#[cfg(target_os = "macos")]
async fn quit_flush_ending(test: &str, mode: &str, wait_ms: &str, ending: Ending) {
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
        ending,
    )
    .await;
}

/// Runs `before_spec` on an app that the spec quits through its own exit,
/// then `after_spec` on the app launched again on the same data dir, home and
/// bundle id. Each phase is told its name in `phase_env` (`before` or
/// `after`), and both are given `file_env` naming a file the first writes for
/// the second, and `extra` as well. With [`Ending::Kill`] the first app is
/// killed once its spec returns, and the time since the spec's last write
/// (`typedAt` in that file, in ms since the epoch) is logged.
#[cfg(target_os = "macos")]
async fn relaunch_between(
    test: &str,
    before_spec: &str,
    after_spec: &str,
    phase_env: &str,
    file_env: &str,
    extra: &[(&str, &Path)],
    ending: Ending,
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
    if ending == Ending::Kill {
        let made: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&made).expect("the first phase's file"))
                .expect("the first phase's file is JSON");
        let typed_at = made["typedAt"]
            .as_u64()
            .expect("typedAt in the first phase's file");
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_millis();
        let app_pid = first.pid;
        webkit_processes("before the kill");
        first.kill_now();
        println!(
            "QUIT_FLUSH_KILL app_pid={app_pid:?} gap_ms={}",
            now.saturating_sub(u128::from(typed_at))
        );
        webkit_processes("after the kill");
    }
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
