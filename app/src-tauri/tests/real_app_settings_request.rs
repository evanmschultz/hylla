//! A settings change an agent asked for survives the REAL desktop app quitting
//! and starting again, and the person's Approve in the restarted app applies it
//! exactly once (DL-631 item 2).
//!
//! The orchestrator asks through `hylla serve` on the app's own data dir, as
//! an agent does. The app quits through its own exit (`app_quit`, the path a
//! person's Quit to "Quit Hylla?" takes), never a signal; it starts again in the
//! background; the person opens the card, presses Approve or deny, then
//! Approve. The setting changes once, `settings.db` records one decision, the
//! board holds one answer, and a second Approve over the real IPC is refused.
//! Each decided card says the outcome in place of the ask, and of eight
//! Approves and Denies racing over the real IPC one or two are told they
//! were decided, never none, and every other is told it was already answered.
//! While another process holds `work.db`'s write lock, a bare Approve over the
//! real IPC returns its true outcome in under 2 s.
//!
//! Opt-in: it opens a window, so it is `#[ignore]`d and a default run reports
//! it SKIPPED; asked for, a missing `HYLLA_REALAPP_BIN` fails it as NOT RUN.

mod real_app;

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use real_app::{RealApp, Reaped, SHOT_DIR_ENV, wdio_bin};
use serde_json::{Value, json};

const TEST: &str = "real_app_settings_request_approved_after_a_relaunch_applies_once";

/// The setting the request changes: "Sessions listed for", a whole number of
/// days with nothing outside `settings.db` to make ready.
const KEY: &str = "board.sessions";

/// The setting the stale request changes: "Largest attachment".
const LIMIT_KEY: &str = "board.attachment_limits";

const MB: u64 = 1024 * 1024;

/// How long another process holds `work.db`'s write lock: past the whole wait
/// the shipped lock policy gives a write.
const HELD: Duration = Duration::from_secs(60);

/// Another process's write lock on a database file, held until released.
struct HeldLock(rusqlite::Connection);

impl HeldLock {
    fn take(path: &Path) -> Self {
        let conn = rusqlite::Connection::open(path).expect("open the file to lock");
        conn.busy_timeout(Duration::from_secs(10))
            .expect("busy timeout");
        conn.execute_batch("BEGIN IMMEDIATE")
            .expect("take the write lock");
        Self(conn)
    }

    fn release(self) {
        self.0
            .execute_batch("ROLLBACK")
            .expect("nothing was written under the lock");
    }
}

/// The column the board declares for completed work, where a decided request
/// goes (DL-561), read beside the app.
fn decided_column(data: &Path) -> String {
    let conn = rusqlite::Connection::open_with_flags(
        data.join("settings.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .expect("open settings.db read-only");
    conn.query_row(
        "SELECT board_column FROM workflow_event_names WHERE name = 'step_completed'",
        [],
        |row| row.get::<_, String>(0),
    )
    .expect("the board declares where completed work goes")
}

/// The column `card` is in and its body, read over the real IPC.
async fn card_read(app: &RealApp, card: &str) -> (String, String) {
    let read = app
        .until_ok(
            "the card's column over IPC",
            Duration::from_secs(20),
            &format!(
                "const done = arguments[arguments.length - 1];
                 window.__TAURI_INTERNALS__.invoke('hylla_kanban_board')
                   .then((b) => {{
                     const c = [...b.free_cards, ...(b.cards ?? [])].find((c) => c.id === {card});
                     done({{ ok: !!c, column: c?.column, body: c?.body }});
                   }})
                   .catch((e) => done({{ ok: false, error: String(e) }}));",
                card = serde_json::to_string(card).expect("json"),
            ),
        )
        .await;
    (
        read["column"].as_str().expect("a column").to_owned(),
        read["body"].as_str().expect("a body").to_owned(),
    )
}

/// The `settings` row `key` holds now, read beside the app.
fn setting(data: &Path, key: &str) -> Option<Value> {
    let conn = rusqlite::Connection::open_with_flags(
        data.join("settings.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .expect("open settings.db read-only");
    conn.busy_timeout(Duration::from_secs(10))
        .expect("busy timeout");
    conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
        row.get::<_, String>(0)
    })
    .ok()
    .map(|v| serde_json::from_str(&v).expect("a settings value is JSON"))
}

/// Every decision `settings.db` recorded on `request`: (decision, changed).
fn decisions(data: &Path, request: &str) -> Vec<(String, i64)> {
    let conn = rusqlite::Connection::open_with_flags(
        data.join("settings.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .expect("open settings.db read-only");
    let mut select = conn
        .prepare("SELECT decision, changed FROM settings_decisions WHERE request = ?1")
        .expect("settings_decisions");
    select
        .query_map([request], |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("decisions")
        .map(|r| r.expect("a decision row"))
        .collect()
}

/// What a settings call answered while it waits for the person.
struct Asked {
    card: String,
    question: String,
}

/// Asks, as an orchestrator does through `hylla serve` on the app's data dir,
/// for what the settings tool `tool` would set from `arguments`. The CLI is
/// the app binary linked as `hylla`, as "Install hylla command" links it.
fn ask(bin: &str, data: &Path, tool: &str, arguments: Value) -> Asked {
    let dir = tempfile::tempdir().expect("cli dir");
    let cli: PathBuf = dir.path().join("hylla");
    std::os::unix::fs::symlink(bin, &cli).expect("link the app binary as hylla");
    let cwd = dir.path().join("cwd");
    std::fs::create_dir_all(&cwd).expect("cwd");
    let mut serve = Command::new(&cli)
        .arg("serve")
        .current_dir(&cwd)
        .env("HYLLA_DATA_DIR", data)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start hylla serve");
    let mut stdin = serve.stdin.take().expect("stdin");
    let mut stdout = BufReader::new(serve.stdout.take().expect("stdout"));
    let mut exchange = |id: i64, method: &str, params: Value| -> Value {
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
        )
        .expect("write a request");
        stdin.flush().expect("flush");
        loop {
            let mut line = String::new();
            let read = stdout.read_line(&mut line).expect("read the serve");
            assert!(read > 0, "the serve closed before answering {method}");
            if let Ok(msg) = serde_json::from_str::<Value>(&line) {
                if msg.get("id") == Some(&json!(id)) {
                    return msg;
                }
            }
        }
    };
    exchange(
        1,
        "initialize",
        json!({"protocolVersion": "2025-11-25", "capabilities": {},
               "clientInfo": {"name": "orchestrator", "version": "0.1.0"}}),
    );
    let answer = exchange(
        2,
        "tools/call",
        json!({"name": tool, "arguments": arguments}),
    );
    drop(stdin);
    let status = serve.wait().expect("the serve ends");
    assert!(status.success(), "hylla serve exited {status:?}");
    let text = answer
        .pointer("/result/content/0/text")
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("no text in {answer}"));
    let body: Value = serde_json::from_str(text).expect("the answer is JSON");
    assert_eq!(body["status"], json!("waiting_for_approval"), "{body}");
    assert_eq!(body["applied"], json!(false), "{body}");
    Asked {
        card: body["card_node_id"].as_str().expect("card").to_owned(),
        question: body["question_id"].as_str().expect("question").to_owned(),
    }
}

/// A page script with `card` bound to the card's id and `sel` to its board
/// button, `done` the WebDriver callback.
fn page(card: &str, body: &str) -> String {
    let card = serde_json::to_string(card).expect("json");
    format!(
        "const done = arguments[arguments.length - 1];
const card = {card};
const sel = `[data-board-card-id=\"${{card}}\"]`;
const byText = (root, text) => [...root.querySelectorAll('button')]
  .find((b) => b.textContent.trim() === text);
try {{ {body} }} catch (e) {{ done({{ ok: false, error: String(e) }}); }}"
    )
}

/// Shows the board pane and waits for `card` on it.
async fn card_on_board(app: &RealApp, card: &str) {
    app.until_ok(
        "the request card on the real board",
        Duration::from_secs(60),
        &page(
            card,
            "if (!document.querySelector(sel)) {
               const board = document.querySelector('[data-panel-id=\"board\"]');
               if (!board) {
                 document.querySelector('aside[data-folded=\"true\"] > button')?.click();
               } else if (board.getAttribute('aria-pressed') === 'false') {
                 board.click();
               }
               done({ ok: false });
             } else { done({ ok: true }); }",
        ),
    )
    .await;
}

/// Quits the app through its own exit, as a person's answered Quit does, and
/// waits for it to end. Nothing is signalled. The page holds no process
/// permission, so `app_quit` is the one exit it has.
async fn quit(app: RealApp) -> Reaped {
    let asked = app
        .run_async(
            "const done = arguments[arguments.length - 1];
             setTimeout(() => window.__TAURI_INTERNALS__.invoke('app_quit'), 300);
             done({ ok: true });",
        )
        .await;
    assert_eq!(asked["ok"], json!(true), "{asked}");
    let mut reaped = app.end().await;
    let deadline = Instant::now() + Duration::from_secs(60);
    while reaped.alive() {
        assert!(
            Instant::now() < deadline,
            "the app did not quit through its own exit within 60s"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    reaped
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens the real app: set HYLLA_REALAPP_BIN, run with --run-ignored only"]
async fn real_app_settings_request_approved_after_a_relaunch_applies_once() {
    let _workspace = real_app::WorkspaceGuard::begin(
        "real_app_settings_request_approved_after_a_relaunch_applies_once",
    );
    let bin = wdio_bin(TEST);
    let data = tempfile::tempdir().expect("data dir");
    let shots = std::env::var(SHOT_DIR_ENV).ok().map(PathBuf::from);
    let shot = |name: &str| {
        shots
            .as_ref()
            .map(|d| d.join(format!("settings-request-{name}.png")))
    };

    let app = RealApp::launch(&bin, data.path()).await;
    let before = setting(data.path(), KEY);
    let now = before
        .as_ref()
        .and_then(|v| v["shown_days"].as_u64())
        .unwrap_or(0);
    let days = now + 11;
    let asked = ask(
        &bin,
        data.path(),
        "hylla_settings_board_sessions_set",
        json!({"shown_days": days}),
    );
    assert_eq!(setting(data.path(), KEY), before, "asking changed nothing");
    card_on_board(&app, &asked.card).await;
    if let Some(path) = shot("asked") {
        app.screenshot(&path).await;
    }

    // A second request, on "Largest attachment", which the person then
    // changes in the app before deciding: it goes stale while the app runs.
    let limit_now = setting(data.path(), LIMIT_KEY)
        .and_then(|v| v["max_bytes"].as_u64())
        .unwrap_or(MB);
    let asked_limit = limit_now + 2 * MB;
    let theirs = limit_now + 5 * MB;
    let stale = ask(
        &bin,
        data.path(),
        "hylla_settings_attachment_limits_set",
        json!({"max_bytes": asked_limit}),
    );
    let set = app
        .run_async_with(
            "const done = arguments[arguments.length - 1];
             window.__TAURI_INTERNALS__.invoke('hylla_attachment_limits_set', { limits: { max_bytes: arguments[0] } })
               .then(() => done({ ok: true }))
               .catch((e) => done({ ok: false, error: String(e) }));",
            json!([theirs]),
        )
        .await;
    assert_eq!(set["ok"], json!(true), "{set}");
    let first = quit(app).await;
    drop(first);
    assert_eq!(
        setting(data.path(), KEY),
        before,
        "quitting applied nothing"
    );

    // The app starts again on the same data, and the request is still there.
    let app = RealApp::launch(&bin, data.path()).await;
    card_on_board(&app, &asked.card).await;
    let shown = app
        .until_ok(
            "the request's change in the card",
            Duration::from_secs(20),
            &page(
                &asked.card,
                "const panel = document.querySelector('[data-testid=\"kanban-card-detail\"]');
                 if (!panel) { document.querySelector(sel).click(); done({ ok: false }); return; }
                 const line = panel.querySelector('[data-setting-change]');
                 done({ ok: !!line,
                        name: line?.querySelector('[data-setting-name]')?.textContent,
                        place: line?.querySelector('[data-setting-where]')?.textContent,
                        to: line?.querySelector('[data-setting-to]')?.textContent,
                        text: panel.textContent });",
            ),
        )
        .await;
    assert_eq!(shown["name"], json!("Sessions listed for"), "{shown}");
    assert_eq!(shown["place"], json!("Settings › Board"), "{shown}");
    assert_eq!(shown["to"], json!(format!("{days} days")), "{shown}");
    let text = shown["text"].as_str().unwrap_or_default();
    assert!(
        !text.contains("board.sessions") && !text.contains("value."),
        "{text}"
    );
    if let Some(path) = shot("relaunched") {
        app.screenshot(&path).await;
    }

    let decided = app
        .until_ok(
            "the approval, accepted",
            Duration::from_secs(30),
            &page(
                &asked.card,
                "const panel = document.querySelector('[data-testid=\"kanban-card-detail\"]');
                 const status = panel.querySelector('[role=\"status\"]')?.textContent ?? '';
                 if (status.includes('Approved:')) { done({ ok: true, status }); return; }
                 const form = panel.querySelector('[data-testid=\"kanban-answer-form\"]');
                 if (!form) {
                   const fold = panel.querySelector('[data-testid=\"composer-fold\"]');
                   if (fold && fold.getAttribute('aria-expanded') === 'false') fold.click();
                   else panel.querySelector('[data-reply-button]')?.click();
                   done({ ok: false, step: 'open the box' });
                   return;
                 }
                 const approve = byText(form, 'Approve');
                 if (approve && approve.getAttribute('aria-disabled') !== 'true' && !window.__approvedOnce) {
                   window.__approvedOnce = true;
                   approve.click();
                 }
                 done({ ok: false, step: 'approve pressed', status });",
            ),
        )
        .await;
    assert!(
        decided["status"]
            .as_str()
            .is_some_and(|s| s.contains("Approved: 1 change applied.")),
        "{decided}"
    );
    assert_eq!(
        setting(data.path(), KEY).and_then(|v| v["shown_days"].as_u64()),
        Some(days),
        "the yes applied it"
    );
    if let Some(path) = shot("approved") {
        app.screenshot(&path).await;
    }
    // Every delivery line in the card names someone, seen in the window.
    let lines = app
        .until_ok(
            "the delivery lines",
            Duration::from_secs(20),
            &page(
                &asked.card,
                "const panel = document.querySelector('[data-testid=\"kanban-card-detail\"]');
                 const names = [...panel.querySelectorAll('[data-delivery-first]')]
                   .map((n) => ({ text: n.textContent, width: n.getBoundingClientRect().width }));
                 done({ ok: names.length > 0, names });",
            ),
        )
        .await;
    for name in lines["names"].as_array().expect("names") {
        assert!(
            name["text"].as_str().is_some_and(|t| !t.trim().is_empty())
                && name["width"].as_f64().is_some_and(|w| w > 8.0),
            "a delivery line names no one: {lines}"
        );
    }

    // A second yes over the real IPC is refused, and the board holds one answer.
    let again = app
        .until_ok(
            "a second approval, refused",
            Duration::from_secs(20),
            &format!(
                "const done = arguments[arguments.length - 1];
                 window.__TAURI_INTERNALS__.invoke('hylla_card_answer', {{ request: {{
                   card_id: {card}, question_id: {question}, text: '', decision: 'approve' }} }})
                   .then(() => done({{ ok: false, error: 'accepted twice' }}))
                   .catch((e) => done({{ ok: true, error: String(e) }}));",
                card = serde_json::to_string(&asked.card).expect("json"),
                question = serde_json::to_string(&asked.question).expect("json"),
            ),
        )
        .await;
    assert!(
        again["error"]
            .as_str()
            .is_some_and(|e| e.contains("already answered")),
        "{again}"
    );
    let board = app
        .until_ok(
            "the board read over IPC",
            Duration::from_secs(20),
            &format!(
                "const done = arguments[arguments.length - 1];
                 window.__TAURI_INTERNALS__.invoke('hylla_kanban_board')
                   .then((b) => {{
                     const card = [...b.free_cards, ...(b.cards ?? [])].find((c) => c.id === {card});
                     const q = card?.questions.find((q) => q.id === {question});
                     done({{ ok: !!q, answers: q?.answers.map((a) => a.body) ?? [] }});
                   }})
                   .catch((e) => done({{ ok: false, error: String(e) }}));",
                card = serde_json::to_string(&asked.card).expect("json"),
                question = serde_json::to_string(&asked.question).expect("json"),
            ),
        )
        .await;
    assert_eq!(
        board["answers"],
        json!(["Approved. 1 change applied."]),
        "{board}"
    );
    // Decided, it no longer waits on the person (DL-561), and the card says
    // what was decided rather than the ask.
    let done = decided_column(data.path());
    assert_eq!(
        card_read(&app, &asked.card).await,
        (done.clone(), "Approved: 1 change applied.".to_owned())
    );

    // The stale request, read after the relaunch: what the setting holds now,
    // said before Approve.
    card_on_board(&app, &stale.card).await;
    let seen = app
        .until_ok(
            "the stale request in the card",
            Duration::from_secs(20),
            &page(
                &stale.card,
                "const panel = document.querySelector('[data-testid=\"kanban-card-detail\"]');
                 const line = panel?.querySelector('[data-setting-change]');
                 if (!panel || !line || !panel.textContent.includes('Largest attachment')) {
                   document.querySelector(sel).click(); done({ ok: false }); return;
                 }
                 done({ ok: true,
                        note: panel.querySelector('[data-testid=\"kanban-settings-stale\"]')?.textContent,
                        from: line.querySelector('[data-setting-from]')?.textContent,
                        changed: line.querySelector('[data-setting-changed]')?.textContent });",
            ),
        )
        .await;
    let now_words = format!("{} MB", theirs / MB);
    assert_eq!(seen["from"], json!(now_words), "{seen}");
    assert_eq!(
        seen["changed"],
        json!(format!("Changed since asked: now {now_words}")),
        "{seen}"
    );
    assert!(
        seen["note"]
            .as_str()
            .is_some_and(|n| n.starts_with("A setting changed since this was asked.")),
        "{seen}"
    );
    if let Some(path) = shot("stale") {
        app.screenshot(&path).await;
    }
    let denied = app
        .until_ok(
            "the stale request, denied",
            Duration::from_secs(30),
            &page(
                &stale.card,
                "const panel = document.querySelector('[data-testid=\"kanban-card-detail\"]');
                 const status = panel.querySelector('[role=\"status\"]')?.textContent ?? '';
                 if (status.includes('Denied:')) { done({ ok: true, status }); return; }
                 const form = panel.querySelector('[data-testid=\"kanban-answer-form\"]');
                 if (!form) {
                   const fold = panel.querySelector('[data-testid=\"composer-fold\"]');
                   if (fold && fold.getAttribute('aria-expanded') === 'false') fold.click();
                   else panel.querySelector('[data-reply-button]')?.click();
                   done({ ok: false, step: 'open the box' });
                   return;
                 }
                 const deny = byText(form, 'Deny');
                 if (deny && deny.getAttribute('aria-disabled') !== 'true' && !window.__deniedOnce) {
                   window.__deniedOnce = true;
                   deny.click();
                 }
                 done({ ok: false, step: 'deny pressed', status });",
            ),
        )
        .await;
    assert!(
        denied["status"]
            .as_str()
            .is_some_and(|s| s.contains("Denied: nothing changed.")),
        "{denied}"
    );
    assert_eq!(
        card_read(&app, &stale.card).await,
        (done.clone(), "Denied: nothing changed.".to_owned())
    );
    if let Some(path) = shot("stale-denied") {
        app.screenshot(&path).await;
    }

    // Eight Approves and Denies race on one request over the real IPC.
    // settings.db records exactly one decision. The call it recorded is told
    // it was decided, so at least one is; a second call asking the same that
    // wrote the board's answer is told so too, so at most two are. Every
    // other is told, in plain words, that it was already answered.
    let raced = ask(
        &bin,
        data.path(),
        "hylla_settings_board_sync_set",
        json!({"mark_poll_ms": 1_234, "archived_page_bytes": 65_536, "comment_timeout_ms": 60_000}),
    );
    let race = app
        .run_async(&format!(
            "const done = arguments[arguments.length - 1];
             const call = (i) => window.__TAURI_INTERNALS__.invoke('hylla_card_answer', {{ request: {{
               card_id: {card}, question_id: {question}, text: i % 2 ? 'no ' + i : '',
               decision: i % 2 ? 'deny' : 'approve' }} }});
             Promise.allSettled([0, 1, 2, 3, 4, 5, 6, 7].map(call)).then((all) => done({{
               ok: true,
               landed: all.filter((r) => r.status === 'fulfilled').length,
               refused: all.filter((r) => r.status === 'rejected').map((r) => String(r.reason)),
             }}));",
            card = serde_json::to_string(&raced.card).expect("json"),
            question = serde_json::to_string(&raced.question).expect("json"),
        ))
        .await;
    let landed = race["landed"].as_u64().expect("a count");
    assert!((1..=2).contains(&landed), "{race}");
    let refused = race["refused"].as_array().expect("refusals");
    assert_eq!(refused.len() as u64 + landed, 8, "{race}");
    for why in refused {
        assert_eq!(
            why,
            &json!(
                "This was already answered, so nothing more was done. The card shows the answer."
            ),
            "{race}"
        );
    }
    let race_decisions = decisions(data.path(), &raced.question);
    assert_eq!(race_decisions.len(), 1, "one decision: {race_decisions:?}");

    // Another process holds work.db's write lock for a minute, past the whole
    // wait the shipped policy gives a write, and the person approves. The
    // screen gives up waiting on the app, reads the card, and says it was
    // approved; no alert says otherwise; every board read in the window shows
    // the card decided, at once.
    let held_request = ask(
        &bin,
        data.path(),
        "hylla_settings_board_sync_set",
        json!({"mark_poll_ms": 1_500, "archived_page_bytes": 65_536, "comment_timeout_ms": 60_000}),
    );
    card_on_board(&app, &held_request.card).await;
    let words = app
        .until_ok(
            "the held request's change in the card",
            Duration::from_secs(20),
            &page(
                &held_request.card,
                "const panel = document.querySelector('[data-testid=\"kanban-card-detail\"]');
                 const lines = panel ? [...panel.querySelectorAll('[data-setting-change]')] : [];
                 if (!panel || !panel.textContent.includes('checks for changes')) {
                   document.querySelector(sel).click(); done({ ok: false }); return;
                 }
                 done({ ok: true, to: lines.map((l) => l.querySelector('[data-setting-to]')?.textContent) });",
            ),
        )
        .await;
    assert!(
        words["to"]
            .as_array()
            .is_some_and(|t| t.iter().any(|t| t == "1.5 seconds")),
        "a time reads in seconds: {words}"
    );
    // A second request for the direct call below, asked before the lock,
    // since asking writes work.db, and on another setting than the held one,
    // whose approval would leave it stale.
    let direct_days = days + 2;
    let direct = ask(
        &bin,
        data.path(),
        "hylla_settings_board_sessions_set",
        json!({"shown_days": direct_days}),
    );
    let lock = HeldLock::take(&data.path().join("work.db"));
    let held_at = Instant::now();
    let shown = app
        .until_ok(
            "the approval under the held lock, shown as approved",
            Duration::from_secs(40),
            &page(
                &held_request.card,
                "const panel = document.querySelector('[data-testid=\"kanban-card-detail\"]');
                 const status = panel.querySelector('[role=\"status\"]')?.textContent ?? '';
                 const alert = panel.querySelector('[role=\"alert\"]')?.textContent ?? null;
                 if (alert !== null) { done({ ok: true, alert, status }); return; }
                 if (status.includes('Approved:')) { done({ ok: true, status }); return; }
                 const form = panel.querySelector('[data-testid=\"kanban-answer-form\"]');
                 if (!form) {
                   const fold = panel.querySelector('[data-testid=\"composer-fold\"]');
                   if (fold && fold.getAttribute('aria-expanded') === 'false') fold.click();
                   else panel.querySelector('[data-reply-button]')?.click();
                   done({ ok: false, step: 'open the box' });
                   return;
                 }
                 const approve = byText(form, 'Approve');
                 if (approve && approve.getAttribute('aria-disabled') !== 'true' && !window.__heldApproved) {
                   window.__heldApproved = true;
                   approve.click();
                 }
                 done({ ok: false, step: 'approve pressed', status });",
            ),
        )
        .await;
    let took = held_at.elapsed();
    assert!(shown["alert"].is_null(), "no alert while held: {shown}");
    // The race may have set the page size already, so the count is read, not
    // assumed; the words are the card's own.
    let status = shown["status"].as_str().unwrap_or_default().to_owned();
    assert!(
        status.contains("Approved: ") && status.contains(" applied."),
        "{shown}"
    );
    assert!(took < HELD, "shown while the lock still held: {took:?}");
    if let Some(path) = shot("held-approved") {
        app.screenshot(&path).await;
    }
    // A board read in the window answers at once, with the card decided.
    let timed = Instant::now();
    let (held_column, held_body) = card_read(&app, &held_request.card).await;
    assert!(
        timed.elapsed() < Duration::from_secs(2),
        "{:?}",
        timed.elapsed()
    );
    assert_eq!(held_column, done);
    assert!(status.contains(&held_body), "{held_body} / {status}");
    let held_decisions = decisions(data.path(), &held_request.question);
    assert_eq!(held_decisions.len(), 1, "{held_decisions:?}");
    assert_eq!(held_decisions[0].0, "approved", "settings.db holds it");

    // The screen's own wait can fall back to reading the board, so the
    // command is timed bare: one Approve over the real IPC, with the lock
    // still held, returns its true outcome once settings.db records it,
    // never after waiting on work.db.
    let still_held = HELD.saturating_sub(held_at.elapsed());
    assert!(
        still_held > Duration::from_secs(10),
        "the lock must still hold for the direct call: {still_held:?}"
    );
    let bare = app
        .run_async(&format!(
            "const done = arguments[arguments.length - 1];
             const started = performance.now();
             window.__TAURI_INTERNALS__.invoke('hylla_card_answer', {{ request: {{
               card_id: {card}, question_id: {question}, text: '', decision: 'approve' }} }})
               .then((r) => done({{ ok: true, ms: performance.now() - started,
                                     answer_id: r?.answer_id ?? null }}))
               .catch((e) => done({{ ok: false, ms: performance.now() - started,
                                      error: String(e) }}));",
            card = serde_json::to_string(&direct.card).expect("json"),
            question = serde_json::to_string(&direct.question).expect("json"),
        ))
        .await;
    let ms = bare["ms"]
        .as_f64()
        .unwrap_or_else(|| panic!("the Approve over the IPC never returned: {bare}"));
    eprintln!("hylla_card_answer under the held work.db returned in {ms:.0} ms: {bare}");
    assert_eq!(
        bare["ok"],
        json!(true),
        "the Approve is told it was approved: {bare}"
    );
    assert!(
        bare["answer_id"].as_str().is_some_and(|id| !id.is_empty()),
        "{bare}"
    );
    assert!(ms < 2_000.0, "the Approve waited on work.db: {ms:.0} ms");
    let direct_decisions = decisions(data.path(), &direct.question);
    assert_eq!(direct_decisions.len(), 1, "{direct_decisions:?}");
    assert_eq!(
        direct_decisions[0].0, "approved",
        "settings.db recorded the bare Approve"
    );
    assert!(
        HELD.saturating_sub(held_at.elapsed()) > Duration::ZERO,
        "measured while the lock still held"
    );
    tokio::time::sleep(HELD.saturating_sub(held_at.elapsed())).await;
    lock.release();

    let second = quit(app).await;
    drop(second);
    assert_eq!(
        setting(data.path(), KEY).and_then(|v| v["shown_days"].as_u64()),
        Some(direct_days),
        "the bare yes, the last one, applied it"
    );
    assert_eq!(
        decisions(data.path(), &asked.question),
        vec![("approved".to_owned(), 1)],
        "one decision, one row written"
    );
    assert_eq!(
        setting(data.path(), LIMIT_KEY).and_then(|v| v["max_bytes"].as_u64()),
        Some(theirs),
        "the denied request left the person's own value"
    );
    assert_eq!(
        decisions(data.path(), &stale.question),
        vec![("denied".to_owned(), 0)]
    );
}
