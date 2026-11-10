//! The board's real-app specs, run against the REAL desktop app:
//! `app/tests/real-app/board.test.ts` (the bell, a card in the board's place,
//! Markdown, the finder, moves and archives, files from a card, a narrow
//! window), `board-send.test.ts` (who a comment and a reply go to),
//! `compose.test.ts` (a new card and a comment, each with a file),
//! `links.test.ts` (links in card text, in the production bundle),
//! `atpicker.test.ts` ("@" picks who a text goes to, `[[` one kind at a time,
//! a card's own recipients changed after it is made), `board-control.test.ts`
//! (moves by key and by AppKit's mouse, pins, archives, the card's menu opened
//! on the press) and `narrow-board.test.ts` (a window narrowed just after a
//! wider one gave a sidebar back keeps the board open). An orchestrator changes
//! the board beside the person through `hylla serve` on the app's own data
//! dir, with the app binary as the CLI.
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

use std::path::Path;

use real_app::Writer;

/// Each spec, and who besides the person writes on the board it reads.
const SPECS: [(&str, Writer); 8] = [
    ("tests/real-app/board.test.ts", Writer::Orchestrator),
    ("tests/real-app/board-send.test.ts", Writer::Orchestrator),
    ("tests/real-app/compose.test.ts", Writer::None),
    ("tests/real-app/links.test.ts", Writer::Orchestrator),
    ("tests/real-app/atpicker.test.ts", Writer::Orchestrator),
    ("tests/real-app/board-control.test.ts", Writer::Orchestrator),
    ("tests/real-app/narrow-board.test.ts", Writer::None),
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

#[test]
fn aggregate_and_selected_recovery_cases_require_live_metadata_observation() {
    let board_send = ["tests/real-app/board-send.test.ts"];
    assert_eq!(real_app::isolated_recovery_cases(&board_send, None), 3);
    for case in [
        "recovers a failed held-thread read without another write or reopening; isolated=true",
        "recovers a failed held-thread read across fixture notice creation and retirement; isolated=true",
        "recovers a failed held-thread read across fixture notice creation and retirement with a forbidden committed comment; isolated=true",
    ] {
        assert_eq!(real_app::isolated_recovery_cases(&board_send, Some(case)), 1);
    }
    for case in [
        "recovers a failed held-thread read without another write or reopening; isolated=false",
        "sends a comment",
    ] {
        assert_eq!(
            real_app::isolated_recovery_cases(&board_send, Some(case)),
            0
        );
    }
    assert_eq!(
        real_app::isolated_recovery_cases(&["tests/real-app/board.test.ts"], None),
        0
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
    // Before anything is seeded, so a missing binary is NOT RUN, not a seed.
    real_app::wdio_bin(test);
    for (spec, writer) in SPECS {
        let data = tempfile::tempdir().expect("data dir");
        declare_quick_board_sync(data.path()).await;
        real_app::run_specs_on_as(test, &[spec], data.path(), writer).await;
    }
}

async fn addressed_receipt_scene(
    data: &std::path::Path,
    prefix: &str,
    title: &str,
    comment_author: &str,
) -> (
    hylla_config::Cascade,
    hylla_work::WorkGraph,
    [hylla_work::WorkNode; 3],
) {
    use hylla_work::{
        Author, DeclaredColumns, NewCard, NewQuestion, NewWorkNode, WorkEdgeKind, WorkGraph,
        WorkLimits,
    };

    let mut cascade = hylla_config::Cascade::new();
    hylla_config::push_shipped_defaults(&mut cascade).expect("definitions");
    assert_eq!(hylla_fe_api::DEVELOPER, "developer", "fixture person");
    let settings_path =
        camino::Utf8PathBuf::from_path_buf(data.join("settings.db")).expect("owned settings path");
    let settings = hylla_settings::SettingsDb::open(&settings_path)
        .await
        .expect("owned settings");
    cascade.push(settings.declared_layer().await.expect("owned declarations"));
    cascade.push(hylla_config::Layer::from_env());
    let columns = settings
        .vocab_column_list(None)
        .await
        .expect("declared columns");
    let columns = DeclaredColumns::new(columns.items.iter().map(|column| column.name.as_str()))
        .expect("columns");
    let path = camino::Utf8PathBuf::from_path_buf(data.join("work.db")).expect("path");
    let graph = WorkGraph::open_at(&path, &cascade)
        .await
        .expect("owned graph");
    receipt_seed_keys_absent(&graph, prefix)
        .await
        .expect("refuse existing fixture keys before creating any fixture node");
    let card = graph
        .create_card(
            NewCard {
                key: prefix.into(),
                author: Author::new("orch").expect("sender"),
                title: title.into(),
                body: "Shared addressed details.".into(),
                column: "backlog".into(),
                to: vec!["developer".into()],
            },
            &columns,
        )
        .await
        .expect("card");
    let question = graph
        .ask(
            &card.id,
            NewQuestion {
                key: format!("{prefix}-question"),
                author: Author::new("orch").expect("sender"),
                title: title.into(),
                body: "Shared addressed details.".into(),
                refs: Vec::new(),
                to: vec!["developer".into()],
                terminal: None,
            },
            &WorkLimits::resolve(&cascade).expect("limits"),
            &[],
        )
        .await
        .expect("question");
    let comment = graph
        .create(
            NewWorkNode {
                kind: hylla_work::WorkNodeKind::Comment,
                key: format!("{prefix}-comment"),
                author: Author::new(comment_author).expect("comment author"),
                body: "Visible but addressed to orch only.".into(),
                to: vec!["orch".into()],
            },
            &[(WorkEdgeKind::On, card.id.clone())],
        )
        .await
        .expect("comment");
    (cascade, graph, [card, question, comment])
}

async fn receipt_seed_keys_absent(
    graph: &hylla_work::WorkGraph,
    prefix: &str,
) -> Result<(), String> {
    use hylla_work::{WorkError, WorkNodeKind};
    for (kind, key) in [
        (WorkNodeKind::Card, prefix.to_owned()),
        (WorkNodeKind::Question, format!("{prefix}-question")),
        (WorkNodeKind::Comment, format!("{prefix}-comment")),
    ] {
        let id = graph.id_for(kind, &key).map_err(|e| e.to_string())?;
        match graph.node(&id).await {
            Err(WorkError::Storage(hylla_storage::StorageError::NodeNotFound { .. })) => {}
            Ok(_) => return Err(format!("fixture key already exists: {key}")),
            Err(error) => return Err(format!("cannot prevalidate fixture key {key}: {error}")),
        }
    }
    Ok(())
}

const RECEIPT_SEED_ROOT: &str = "HYLLA_RECEIPT_SEED_ROOT";

// Resolution is injected so the controls need no filesystem writes or cleanup.
fn receipt_seed_root(
    root: Option<&std::ffi::OsStr>,
    scratch: Option<&std::ffi::OsStr>,
    resolve: impl Fn(&std::path::Path) -> std::io::Result<std::path::PathBuf>,
) -> Result<std::path::PathBuf, String> {
    use std::path::{Component, Path};
    let root = Path::new(root.ok_or("missing HYLLA_RECEIPT_SEED_ROOT")?);
    let scratch = Path::new(scratch.ok_or("missing CASCADE_SCRATCH_ROOT")?);
    for path in [root, scratch] {
        if !path.is_absolute()
            || path
                .components()
                .any(|part| matches!(part, Component::ParentDir | Component::CurDir))
        {
            return Err("seed and scratch roots must be absolute without traversal".into());
        }
    }
    let resolved_scratch = resolve(scratch).map_err(|e| format!("resolve scratch: {e}"))?;
    if resolved_scratch.as_os_str() != scratch.as_os_str() {
        return Err("scratch root must be canonical without symlinks".into());
    }
    let allowed = resolved_scratch.join("hylla-lanetest-rcptmeta/data");
    if root.as_os_str() != allowed.as_os_str() {
        return Err("seed root must be exactly scratch/hylla-lanetest-rcptmeta/data".into());
    }
    let resolved = resolve(root).map_err(|e| format!("resolve seed: {e}"))?;
    if resolved.as_os_str() != root.as_os_str() {
        return Err("seed root contains a symlink or escapes the owned lane".into());
    }
    Ok(resolved)
}

#[test]
fn receipt_seed_root_refuses_missing_relative_foreign_and_symlink_escape() {
    use std::ffi::OsStr;
    use std::path::{Path, PathBuf};
    let owned = "/scratch/hylla-lanetest-rcptmeta/data";
    let check = |root: Option<&str>, scratch: Option<&str>, resolved: &str| {
        receipt_seed_root(root.map(OsStr::new), scratch.map(OsStr::new), |path| {
            Ok(if path == Path::new("/scratch") {
                PathBuf::from("/scratch")
            } else {
                PathBuf::from(resolved)
            })
        })
    };
    assert_eq!(
        check(Some(owned), Some("/scratch"), owned),
        Ok(PathBuf::from(owned))
    );
    for root in [
        None,
        Some("relative/receipt-simulator"),
        Some("/scratch/hylla-lanetest-other/receipt-simulator"),
        Some("/scratch/hylla-lanetest-rcptmeta"),
        Some("/scratch/hylla-lanetest-rcptmeta/receipt-simulator"),
        Some("/scratch/hylla-lanetest-rcptmeta/data/nested"),
        Some("/scratch/hylla-lanetest-rcptmeta/data/"),
        Some("/scratch/hylla-lanetest-rcptmeta/./data"),
        Some("/scratch/hylla-lanetest-rcptmeta/../user-data"),
        Some("/Users/person/Hylla"),
    ] {
        assert!(check(root, Some("/scratch"), owned).is_err(), "{root:?}");
    }
    assert!(check(Some(owned), None, owned).is_err());
    assert!(check(Some(owned), Some("relative"), owned).is_err());
    assert!(receipt_seed_root(
        Some(OsStr::new(owned)),
        Some(OsStr::new("/scratch")),
        |path| {
            Ok(if path == Path::new("/scratch") {
                PathBuf::from("/actual-scratch")
            } else {
                PathBuf::from(owned)
            })
        }
    )
    .is_err());
    assert!(check(Some(owned), Some("/scratch"), "/Users/person/Hylla").is_err());
    assert!(check(
        Some(owned),
        Some("/scratch"),
        "/scratch/hylla-lanetest-other/data"
    )
    .is_err());
    assert!(receipt_seed_root(
        Some(OsStr::new(owned)),
        Some(OsStr::new("/scratch")),
        |_| { Err(std::io::Error::from(std::io::ErrorKind::NotFound)) }
    )
    .is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn receipt_seed_keys_preserve_existing_state_and_refuse_each_collision() {
    use hylla_work::{Author, NewQuestion, NewWorkNode, WorkEdgeKind, WorkLimits, WorkNodeKind};
    let data = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("owned data");
    let (cascade, graph, [card, question, comment]) =
        addressed_receipt_scene(data.path(), "existing", "Keep existing state", "developer").await;
    let mark = graph.high_water().await.expect("existing graph clock");
    receipt_seed_keys_absent(&graph, "available")
        .await
        .expect("unrelated rows allowed");
    assert!(receipt_seed_keys_absent(&graph, "existing")
        .await
        .expect_err("card collision")
        .contains("fixture key already exists: existing"));
    assert_eq!(graph.high_water().await.expect("unchanged clock"), mark);
    graph
        .ask(
            &card.id,
            NewQuestion {
                key: "question-only-question".into(),
                author: Author::new("orch").expect("sender"),
                title: "Keep question".into(),
                body: "Keep question body".into(),
                refs: Vec::new(),
                to: vec!["developer".into()],
                terminal: None,
            },
            &WorkLimits::resolve(&cascade).expect("limits"),
            &[],
        )
        .await
        .expect("partial question state");
    graph
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "comment-only-comment".into(),
                author: Author::new("developer").expect("author"),
                body: "Keep comment body".into(),
                to: vec!["orch".into()],
            },
            &[(WorkEdgeKind::On, card.id.clone())],
        )
        .await
        .expect("partial comment state");
    let mark = graph.high_water().await.expect("partial graph clock");
    for (prefix, key) in [
        ("question-only", "question-only-question"),
        ("comment-only", "comment-only-comment"),
    ] {
        assert_eq!(
            receipt_seed_keys_absent(&graph, prefix).await,
            Err(format!("fixture key already exists: {key}"))
        );
    }
    assert_eq!(
        graph.high_water().await.expect("unchanged graph clock"),
        mark
    );
    for node in [card, question, comment] {
        let durable = graph.node(&node.id).await.expect("existing node retained");
        assert_eq!(durable.uuid, node.uuid);
        assert_eq!(durable.body, node.body);
        assert_eq!(durable.sent_at, node.sent_at);
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opt-in fixture write: requires HYLLA_RECEIPT_SEED_ROOT in owned rcptmeta scratch"]
async fn seed_receipt_simulator_scene() {
    let data = receipt_seed_root(
        std::env::var_os(RECEIPT_SEED_ROOT).as_deref(),
        std::env::var_os("CASCADE_SCRATCH_ROOT").as_deref(),
        |path| std::fs::canonicalize(path),
    )
    .expect("refuse unsafe receipt seed root before writing");
    let scratch = std::env::var_os("CASCADE_SCRATCH_ROOT").expect("declared scratch root");
    assert!(
        std::path::Path::new(&scratch)
            .join(".hylla-scratch-root")
            .is_file(),
        "scratch root must carry its declaration marker"
    );
    assert!(data.is_dir(), "seed root must be an existing directory");
    let marker = data
        .parent()
        .expect("lane directory")
        .join(".hylla-lanetest");
    assert_eq!(
        std::fs::canonicalize(&marker).expect("owned lane marker"),
        marker,
        "lane marker must not be a symlink"
    );
    assert_eq!(
        std::fs::read_to_string(&marker)
            .expect("lane marker")
            .trim(),
        "rcptmeta",
        "refuse a foreign lane marker"
    );
    for name in ["work.db", "settings.db"] {
        let path = data.join(name);
        assert!(path.is_file(), "seed uses the app's existing {name}");
        assert_eq!(
            std::fs::canonicalize(&path).expect("owned database"),
            path,
            "refuse a symlinked fixture database"
        );
        for suffix in ["-wal", "-shm", "-journal"] {
            let sidecar = data.join(format!("{name}{suffix}"));
            match std::fs::symlink_metadata(&sidecar) {
                Ok(metadata) => assert!(
                    metadata.file_type().is_file(),
                    "refuse a symlink or non-file database sidecar"
                ),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => panic!("cannot inspect database sidecar: {error}"),
            }
        }
    }
    let (_, graph, nodes) = addressed_receipt_scene(
        &data,
        "rcptmeta-simulator-received",
        "Receipt simulator proof",
        "developer",
    )
    .await;
    let ids: Vec<_> = nodes.iter().map(|node| node.id.clone()).collect();
    let receipts = graph
        .receipts_of(&ids)
        .await
        .expect("initial receipt metadata");
    assert!(receipts.values().all(Vec::is_empty), "never seed Received");
    for ((kind, key), node) in [
        ("card", "rcptmeta-simulator-received"),
        ("question", "rcptmeta-simulator-received-question"),
        ("comment", "rcptmeta-simulator-received-comment"),
    ]
    .into_iter()
    .zip(nodes.iter())
    {
        println!("receipt simulator {kind}: key={key} id={}", node.id);
    }
    println!("receipt simulator data root: {}", data.display());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_addressed_bodies_record_received_without_graph_writes() {
    use hylla_work::{ReceiptStage, WorkGraph, WorkNodeKind};
    let data = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("owned data");
    let (cascade, graph, [card, question, comment]) =
        addressed_receipt_scene(data.path(), "realapp-received", "Receipt exposure", "orch").await;
    let path = camino::Utf8PathBuf::from_path_buf(data.path().join("work.db")).expect("path");
    let mark = graph.high_water().await.expect("before graph clock");
    let mut sent_times = Vec::new();
    for id in [&card.id, &question.id, &comment.id] {
        let node = graph.node(id).await.expect("before receipt metadata");
        sent_times.push((id.clone(), node.sent_at));
    }
    real_app::run_specs_on(
        "real_app_addressed_bodies_record_received_without_graph_writes",
        &["tests/real-app/board-received.test.ts"],
        data.path(),
        &[
            (
                "HYLLA_RECEIVED_CARD",
                std::path::Path::new(card.id.as_str()),
            ),
            (
                "HYLLA_RECEIVED_QUESTION",
                std::path::Path::new(question.id.as_str()),
            ),
        ],
    )
    .await;
    let reopened = WorkGraph::open_at(&path, &cascade)
        .await
        .expect("reopened graph");
    assert_eq!(
        reopened.high_water().await.expect("after graph clock"),
        mark
    );
    for (id, sent_at) in sent_times {
        assert_eq!(
            reopened.node(&id).await.expect("durable item").sent_at,
            sent_at,
            "receipt metadata must not restamp {id}"
        );
    }
    let receipts = reopened
        .receipts_of(&[card.id.clone(), question.id.clone(), comment.id.clone()])
        .await
        .expect("durable receipt rows");
    for id in [&card.id, &question.id] {
        let rows = &receipts[id];
        assert_eq!(
            rows.len(),
            1,
            "one durable metadata receipt for {id}: {rows:?}"
        );
        assert_eq!(rows[0].stage, ReceiptStage::Received);
        assert_eq!(rows[0].to.as_str(), "developer");
    }
    assert!(
        receipts[&comment.id].is_empty(),
        "foreign recipient is not acknowledged"
    );
    assert!(reopened
        .nodes_of(WorkNodeKind::Receipt)
        .await
        .expect("graph receipts")
        .is_empty());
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
async fn real_app_header_stays_open_after_title_press_and_typing() {
    real_app::run_case_as(
        "real_app_header_stays_open_after_title_press_and_typing",
        "tests/real-app/board.test.ts",
        "the board on the real desktop app keeps the same answer box, draft and selection through a native title press and continued typing",
        Writer::Orchestrator,
    )
    .await;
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
