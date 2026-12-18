//! Each deep card write an agent session makes through this server stays within a tripwire stack:
//! twice what it needs in this build. A tool call runs as a task rmcp spawns on the
//! `hylla serve` runtime (`hylla_cli::host::main_with`, a multi-thread tokio runtime with
//! tokio's 2 MiB worker stack), so its frames sit above the board's own. Each case is sent as a
//! JSON-RPC `tools/call` over rmcp's real service loop, in a process of its own, since a stack
//! overflow aborts the whole process.
//!
//! The rows were measured on this Mac only: macOS on aarch64, with the workspace's pinned
//! toolchain and its test profile. Frame sizes change with the target and with coverage
//! instrumentation, so the module is compiled only for that target, and under cargo-llvm-cov,
//! which sets `cfg(coverage)`, both tests are declared skips. Elsewhere no row was measured, so
//! none is asserted.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_settings::{
    BoardAliases, BoardNames, QueueStateMeans, SettingsDb, shipped_board_queue,
    shipped_board_settled,
};
use hylla_work::{BoardColumns, DeclaredColumns, NewCard, QueueRules, WorkLimits};
use serde_json::{Value, json};

use super::*;
use crate::ScopeBinding;

/// The deep card writes a session makes, each sent to its tool as an agent sends it: its name,
/// the stack it needs under the test profile (measured at 32 KiB steps), and its tripwire, twice
/// that need rounded up to the next 64 KiB. All sizes in KiB.
///
/// - `move_running`: the orchestrator moves a ticket with a card under it into Running, and
///   the free card under it enters with it, in the same write.
/// - `move_done`: a session moves its own card, which sits under another, into Done, which
///   finishes its duty and frees the duty that waited on it.
/// - `edit_links`: the orchestrator edits a card's title and text with a link to another card.
/// - `answer`: the orchestrator answers a question, with a link.
/// - `comment_link`: a comment with a link.
/// - `ask_link`: a question with a link.
/// - `create_link`: a new card with a link.
/// - `settings_ask`: the orchestrator asks the person to approve a settings change, which runs
///   the settings tool against a copy of `settings.db` and puts the question on the board.
const STACK_CASES: [StackCase; 8] = [
    // case,          need, tripwire
    ("move_running", 192, 384),
    ("move_done", 192, 384),
    ("edit_links", 192, 384),
    ("answer", 160, 320),
    ("comment_link", 128, 256),
    ("ask_link", 128, 256),
    ("create_link", 128, 256),
    // Not measured: its tripwire is the largest row's until a measurement replaces it.
    ("settings_ask", 192, 384),
];

/// A case's name, its measured need and its tripwire, in KiB.
type StackCase = (&'static str, usize, usize);

/// The case a stand-in runs.
const CASE_ENV: &str = "HYLLA_TEST_MCP_STACK_CASE";
/// The stack, in bytes, of each thread of the runtime the stand-in serves on.
const STACK_ENV: &str = "HYLLA_TEST_MCP_STACK_BYTES";
/// The folder the parent made for a stand-in's stores, so it goes however the child ends.
const ROOT_ENV: &str = "HYLLA_TEST_MCP_STACK_ROOT";

/// The stack the stand-in seeds its board on, so seeding never decides a case.
const SEED_STACK: usize = 8 * 1024 * 1024;

/// The line a stand-in prints, with its case, once its write has landed, so a run that matched
/// no test cannot pass.
const LANDED: &str = "mcp stack case landed:";
/// The line a stand-in prints, with its case, once its board is seeded, so a failed seed is told
/// apart from a failed write.
const SEEDED: &str = "mcp stack case seeded:";
/// The line a stand-in prints, with its case, when the tool answered with an error it was not
/// meant to.
const REFUSED: &str = "mcp stack case refused:";
/// What Rust's stack guard writes to stderr before it aborts on an overflow.
const OVERFLOWED: &str = "has overflowed its stack";

/// How long one stand-in may run before it is killed. A case takes a few seconds at most here;
/// a serve that never answers would otherwise hold the test until nextest's slow-timeout ends it
/// without naming the case.
const CASE_DEADLINE: Duration = Duration::from_secs(30);

/// Every column these tests put a card in.
const COLUMNS: [&str; 4] = ["backlog", "ready", "running", "done"];

/// Each deep card write a session makes finishes on its tripwire stack.
///
/// The production worker has 2 MiB: tokio's default, which `main_with` keeps. An unoptimised
/// build needs about five times what the nightly needs, so a doubling here is the earliest
/// sign that the debug build nears 2 MiB. The rows are sized for `CARGO_PROFILE_TEST_OPT_LEVEL=1`
/// in `.github/workflows/nightly.yml`: if that setting changes, measure again.
/// Set `CARGO_PROFILE_TEST_OPT_LEVEL=1` for a manual `cargo xtask ci-job timing` too.
#[test]
#[cfg_attr(
    coverage,
    ignore = "SKIP: the rows were measured without coverage instrumentation"
)]
fn each_deep_card_tool_write_fits_a_worker_stack() {
    for (case, need, tripwire) in STACK_CASES {
        let (outcome, said) = run_stand_in(case, tripwire * 1024);
        match outcome {
            Outcome::Landed => {}
            Outcome::Overflowed => panic!(
                "{case}: the stack overflowed on its tripwire of {tripwire} KiB, twice its \
                 measured need of {need} KiB: find the new large future (an awaited future held \
                 in a caller's frame) and box it at its boundary, or, if the growth is wanted, \
                 measure again and raise this case's row\n{said}"
            ),
            other => panic!("{case}: {}\n{said}", other.what()),
        }
    }
}

/// The guard measures: a case at half its measured need overflows. One case only, since each
/// overflow aborts a process and macOS writes a crash report for it.
///
/// Run it by hand after a change to the guard, by route 2:
/// `cargo nextest run -p hylla-mcp --run-ignored only -E 'test(a_case_at_half_its_need_overflows)'`.
/// It is not run every time, since the forced overflow leaves one macOS crash report in the
/// person's Library on every run.
#[test]
#[ignore = "run by hand after a change to the guard: the overflow it forces leaves one macOS crash report; card 823c76c3-fa57-47b6-8689-c29705745f79"]
fn a_case_at_half_its_need_overflows() {
    let (case, need, _) = STACK_CASES[0];
    let (outcome, said) = run_stand_in(case, need / 2 * 1024);
    assert!(
        matches!(outcome, Outcome::Overflowed),
        "{case}: at half its measured need of {need} KiB it did not overflow but {}: the \
         stand-in no longer runs on the stack it is given\n{said}",
        outcome.what()
    );
}

/// How a stand-in ended.
#[derive(Debug)]
enum Outcome {
    /// Its write landed.
    Landed,
    /// Rust's stack guard aborted it.
    Overflowed,
    /// It ended before its board was seeded.
    SeedFailed,
    /// The tool answered the write with an error.
    Refused,
    /// It ran past [`CASE_DEADLINE`] and was killed.
    TimedOut,
    /// It ended another way after its seed: the write's answer or the check after it failed.
    Failed,
}

impl Outcome {
    /// What happened, in words for a failure message.
    fn what(&self) -> &'static str {
        match self {
            Self::Landed => "the write landed",
            Self::Overflowed => "the stack overflowed",
            Self::SeedFailed => "the seed failed before the write was sent: a fixture fault",
            Self::Refused => "the tool answered the write with an error",
            Self::TimedOut => "the stand-in ran past its deadline and was killed",
            Self::Failed => {
                "the write ended without landing: its answer or the check after it failed"
            }
        }
    }
}

/// Runs the stand-in for `case` in a process of its own, every runtime thread `stack` bytes,
/// and says how it ended, with what it printed. Its folder goes on every path.
fn run_stand_in(case: &str, stack: usize) -> (Outcome, String) {
    let name = module_path!()
        .split_once("::")
        .map(|(_, rest)| format!("{rest}::stack_case_stand_in"))
        .expect("a crate-qualified module path");
    let root = tempfile::tempdir().expect("tempdir");
    let mut child = std::process::Command::new(std::env::current_exe().expect("this binary"))
        .args([name.as_str(), "--exact", "--ignored", "--nocapture"])
        .env(CASE_ENV, case)
        .env(STACK_ENV, stack.to_string())
        .env(ROOT_ENV, root.path())
        // The stack the serve's threads get, not one a runner's setting widened.
        .env_remove("RUST_MIN_STACK")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("the stand-in starts");
    // Each pipe is read to its end on a thread of its own, so the deadline below can kill a
    // stand-in that never ends while this thread still holds it.
    let (send, done) = mpsc::channel();
    drain(child.stdout.take().expect("piped"), 0, send.clone());
    drain(child.stderr.take().expect("piped"), 1, send);
    let deadline = Instant::now() + CASE_DEADLINE;
    let mut pipes = [Vec::new(), Vec::new()];
    let mut timed_out = false;
    for _ in 0..2 {
        match done.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok((which, bytes)) => pipes[which] = bytes,
            Err(_) => {
                timed_out = true;
                break;
            }
        }
    }
    if timed_out {
        let _ = child.kill();
    }
    let status = child.wait().expect("the stand-in is reaped");
    let [stdout, stderr] = pipes.map(|p| String::from_utf8_lossy(&p).into_owned());
    // At a line's end: a libtest that runs one test at a time prints the test's name with no
    // line break before the test's own output.
    let printed = |marker: &str| {
        let line = format!("{marker} {case}");
        stdout.lines().any(|l| l.ends_with(&line))
    };
    let outcome = if timed_out {
        Outcome::TimedOut
    } else if status.success() && printed(LANDED) {
        Outcome::Landed
    } else if stderr.contains(OVERFLOWED) {
        Outcome::Overflowed
    } else if !printed(SEEDED) {
        Outcome::SeedFailed
    } else if printed(REFUSED) {
        Outcome::Refused
    } else {
        Outcome::Failed
    };
    let said = format!("{status:?}\n{stdout}\n{stderr}");
    (outcome, said)
}

/// Reads `pipe` to its end on a thread of its own and sends its bytes, tagged `which`.
fn drain(
    mut pipe: impl std::io::Read + Send + 'static,
    which: usize,
    send: mpsc::Sender<(usize, Vec<u8>)>,
) {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = pipe.read_to_end(&mut bytes);
        let _ = send.send((which, bytes));
    });
}

/// Not a test: the write `each_deep_card_tool_write_fits_a_worker_stack` runs in a process of
/// its own. Ignored so a normal run reports it skipped; with no case named, as in a bulk run of
/// ignored tests, it runs nothing.
#[test]
#[ignore = "run by each_deep_card_tool_write_fits_a_worker_stack in a process of its own"]
fn stack_case_stand_in() {
    let Ok(case) = std::env::var(CASE_ENV) else {
        return;
    };
    let stack: usize = std::env::var(STACK_ENV)
        .expect("the parent names the stack")
        .parse()
        .expect("a byte count");
    let root =
        std::path::PathBuf::from(std::env::var_os(ROOT_ENV).expect("the parent names the folder"));
    let seeding = runtime(SEED_STACK);
    let call = seeding
        .block_on(seeding.spawn({
            let root = root.clone();
            let case = case.clone();
            async move { seed(&case, &root).await }
        }))
        .expect("the seed ends");
    drop(seeding);
    println!("{SEEDED} {case}");

    let serving = runtime(stack);
    let reply = serving.block_on(async {
        let server = serve(&root, call.speaker).await;
        let (running, mut client) =
            crate::tests_session_end::serve_fixture(server, 64 * 1024).await;
        client
            .send(&json!({
                "jsonrpc": "2.0", "id": 2, "method": "tools/call",
                "params": {"name": call.tool, "arguments": call.arguments},
            }))
            .await;
        let reply = loop {
            let line = client.line().await.expect("the serve answers");
            if line["id"] == json!(2) {
                break line;
            }
        };
        if let Some(card) = &call.freed {
            // The release runs after the move's own write and its failure is only reported
            // beside it, so the freed duty itself is read.
            let row = work(&root)
                .await
                .assignment(card, None)
                .await
                .expect("read")
                .expect("the waiting duty");
            assert!(row.record.offer.is_some(), "{case}: handed over: {row:?}");
        }
        drop(client);
        let _ = running.cancel().await;
        reply
    });
    // A settings ask answers as an error that says it waits for the person's yes; any other
    // error, or a settings ask that did not wait, is a refusal.
    let is_error = reply["result"]["isError"] == json!(true);
    if reply.get("error").is_some() || is_error != call.waits {
        println!("{REFUSED} {case}");
        panic!("{case}: {reply}");
    }
    let text = reply["result"]["content"][0]["text"]
        .as_str()
        .expect("a text result");
    let out: Value = serde_json::from_str(text).expect("a JSON result");
    let (field, want) = &call.expect;
    assert_eq!(&out[field], want, "{case}: {out}");
    println!("{LANDED} {case}");
}

/// A multi-thread runtime as the serve's, each of its threads `stack` bytes.
fn runtime(stack: usize) -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .thread_stack_size(stack)
        .enable_all()
        .build()
        .expect("the runtime")
}

/// The call a case sends, and what it checks after.
struct Call {
    /// The session the serve speaks as, through a board channel; none for the orchestrator.
    speaker: Option<&'static str>,
    tool: &'static str,
    arguments: Value,
    /// A field of the tool's answer that only a successful handler sets, and its value.
    expect: (&'static str, Value),
    /// Whether the answer is the error that says the call waits for the person's yes.
    waits: bool,
    /// The card whose waiting duty the write frees.
    freed: Option<NodeId>,
}

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

fn limits() -> WorkLimits {
    WorkLimits::resolve(&cascade()).expect("limits")
}

async fn work(root: &Path) -> WorkGraph {
    let path = Utf8PathBuf::from_path_buf(root.join("work.db")).expect("utf8");
    WorkGraph::open_at(&path, &cascade())
        .await
        .expect("work.db")
}

async fn settings(root: &Path) -> SettingsDb {
    SettingsDb::open(Utf8PathBuf::from_path_buf(root.join("settings.db")).expect("utf8"))
        .await
        .expect("settings.db")
}

async fn serve(root: &Path, speaker: Option<&str>) -> HyllaServer {
    let corpus = hylla_storage_sqlite::SqliteStorage::open_in_memory()
        .await
        .expect("corpus");
    let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(corpus))
        .with_notify(hylla_config::NotifyConfig::Disabled)
        // Every `hylla serve` records each call in audit.db, around the tool's own frames.
        .with_audit(hylla_audit::AuditDb::open_in_memory().await.expect("audit"))
        .with_settings(settings(root).await)
        .with_work_limits(limits())
        .with_work(work(root).await);
    match speaker {
        Some(name) => server.with_board_channel(crate::board_channel::BoardChannel::new(
            std::time::Duration::from_millis(1),
            Author::new(name).expect("author"),
            None,
        )),
        None => server,
    }
}

/// A card `key` in `column` made by the orchestrator, under `parent` when given.
async fn card(work: &WorkGraph, key: &str, column: &str, parent: Option<&WorkNode>) -> WorkNode {
    work.create_card_referencing(
        NewCard {
            key: key.to_owned(),
            author: Author::new("orch").expect("author"),
            title: key.to_owned(),
            column: column.to_owned(),
            body: "body".to_owned(),
            to: Vec::new(),
        },
        &DeclaredColumns::new(COLUMNS).expect("columns"),
        &limits(),
        Vec::new(),
        &[],
        parent.map(|p| &p.id),
    )
    .await
    .expect("card")
}

/// A duty for `who` on `on`, waiting on `blocked_by`; started when `started`.
async fn duty(
    work: &WorkGraph,
    on: &WorkNode,
    who: &str,
    blocked_by: Vec<NodeId>,
    started: bool,
) -> hylla_work::Assignment {
    let mut queue = shipped_board_queue().expect("the seed");
    queue.triggers.clear();
    let sight = Sight::new(Reader::Agent, BTreeSet::new());
    let names = BoardNames::new(
        BoardAliases {
            aliases: BTreeMap::new(),
        },
        Vec::new(),
    );
    let columns = BoardColumns::new(COLUMNS, &BTreeSet::new());
    let settled = shipped_board_settled().expect("the seed");
    let rules = QueueRules {
        queue: &queue,
        sight: &sight,
        names: &names,
        columns: &columns,
        settled: &settled,
    };
    let state_of = |means| {
        queue
            .states
            .iter()
            .find(|s| s.means == means)
            .expect("declared")
            .name
            .clone()
    };
    let row = work
        .assignment_set(
            hylla_work::AssignmentSet {
                card: on.id.clone(),
                duty: None,
                owner: Some("orch".to_owned()),
                assignee: Some(who.to_owned()),
                rank: Some(1),
                state: state_of(QueueStateMeans::Waiting),
                blocked_by,
                scope: "scope".to_owned(),
                author: Author::new("orch").expect("author"),
            },
            None,
            rules,
            &[who.to_owned()],
            &limits(),
        )
        .await
        .expect("the duty");
    if !started {
        return row;
    }
    work.assignment_report(
        who,
        &row.id,
        row.version,
        &state_of(QueueStateMeans::Active),
        None,
        rules,
        &limits(),
    )
    .await
    .expect("started")
}

/// A link to the card `other`, as an agent writes one.
fn link_to_other() -> Value {
    json!([{ "key": "o", "target": { "kind": "card", "card_id": "other" } }])
}

/// Seeds `case` in fresh stores under `root` and says what to send.
async fn seed(case: &str, root: &Path) -> Call {
    let settings = settings(root).await;
    hylla_work::board_columns(&settings).await.expect("columns");
    settings
        .seed_default_board_queue()
        .await
        .expect("the queue");
    settings
        .seed_default_board_delivery()
        .await
        .expect("the delivery row");
    let work = work(root).await;
    card(&work, "other", "ready", None).await;
    let orch = |tool, arguments, field, want| Call {
        speaker: None,
        tool,
        arguments,
        expect: (field, want),
        waits: false,
        freed: None,
    };
    match case {
        "move_running" => {
            let ticket = card(&work, "ticket", "backlog", None).await;
            let under = card(&work, "under", "backlog", Some(&ticket)).await;
            duty(&work, &under, "b-an1", Vec::new(), false).await;
            orch(
                "hylla_card_move",
                json!({"card_key": "ticket", "author": "orch", "column": "running"}),
                "entered",
                json!([under.id.to_string()]),
            )
        }
        "move_done" => {
            let parent = card(&work, "parent", "ready", None).await;
            let a = card(&work, "a", "ready", Some(&parent)).await;
            let b = card(&work, "b", "ready", None).await;
            let r1 = duty(&work, &a, "b-an1", Vec::new(), true).await;
            let waiting = duty(&work, &b, "b-an2", vec![r1.id.clone()], false).await;
            // Not yet handed over, so the check after the write sees what it freed.
            assert!(waiting.record.offer.is_none(), "{waiting:?}");
            Call {
                speaker: Some("b-an1"),
                tool: "hylla_card_move",
                arguments: json!({"card_key": "a", "author": "b-an1", "column": "done"}),
                expect: ("finished", json!([r1.id.to_string()])),
                waits: false,
                freed: Some(b.id),
            }
        }
        "edit_links" => {
            card(&work, "own", "ready", None).await;
            orch(
                "hylla_card_edit",
                json!({
                    "card_key": "own", "author": "orch", "title": "own, edited",
                    "body": "Edited, with [a link](./ref/o).", "links": link_to_other(),
                }),
                "card_id",
                json!("own"),
            )
        }
        "answer" => {
            card(&work, "asked", "ready", None).await;
            let server = serve(root, None).await;
            let asked = server
                .run_question_ask(QuestionAskParams {
                    card_id: "asked".into(),
                    author: "orch".into(),
                    title: "Which one?".into(),
                    body: "Pick one.".into(),
                    ..QuestionAskParams::default()
                })
                .await
                .expect("asked");
            orch(
                "hylla_question_answer",
                json!({
                    "question_id": asked.node_id, "author": "orch",
                    "body": "This one: [a link](./ref/o).", "links": link_to_other(),
                }),
                "kind",
                json!("work.answer"),
            )
        }
        "comment_link" => orch(
            "hylla_card_comment",
            json!({
                "card_key": "other", "author": "orch",
                "body": "A note on [itself](./ref/o).", "links": link_to_other(),
            }),
            "kind",
            json!("work.comment"),
        ),
        "ask_link" => orch(
            "hylla_question_ask",
            json!({
                "card_id": "other", "author": "orch", "title": "This?",
                "body": "See [it](./ref/o).", "links": link_to_other(),
            }),
            "kind",
            json!("work.question"),
        ),
        "create_link" => orch(
            "hylla_card_create",
            json!({
                "card_id": "made", "author": "orch", "column": "ready", "title": "Made",
                "body": "Beside [other](./ref/o).", "links": link_to_other(),
            }),
            "kind",
            json!("work.card"),
        ),
        "settings_ask" => Call {
            waits: true,
            ..orch(
                "hylla_settings_request",
                json!({
                    "calls": [{
                        "tool": "hylla_settings_board_sessions_set",
                        "arguments": {"shown_days": 17},
                    }],
                    "reason": "A longer picker.",
                }),
                "status",
                json!("waiting_for_approval"),
            )
        },
        other => panic!("no stack case {other}"),
    }
}
