//! Native IPC and orderly exit must keep saved board work while its provider waits.

#![cfg(target_os = "macos")]

mod real_app;

use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use camino::Utf8PathBuf;
use hylla_config::Cascade;
use hylla_settings::SettingsDb;
use hylla_test_support::fixture_server::{
    spawn_bag_of_words_embeddings_server, spawn_bag_of_words_embeddings_server_holding, EmbedHold,
};
use hylla_work::WorkGraph;
use real_app::{wdio_bin, RealApp, SHOT_DIR_ENV};
use serde_json::{json, Value};

// Only the external provider is substituted; IPC, jobs and vector publication stay real.
struct ScopedEmbeddingProvider {
    base_url: String,
    calls: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<io::Result<()>>>,
}

impl ScopedEmbeddingProvider {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("owned provider listener");
        listener.set_nonblocking(true).expect("bounded accept");
        let base_url = format!(
            "http://{}",
            listener.local_addr().expect("provider address")
        );
        let stop = Arc::new(AtomicBool::new(false));
        let calls = Arc::new(AtomicUsize::new(0));
        let stopped = stop.clone();
        let counter = calls.clone();
        let worker = std::thread::spawn(move || {
            while !stopped.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        stream.set_nonblocking(true)?;
                        match serve_scoped_embedding(&mut stream, &stopped, &counter) {
                            Err(_) if stopped.load(Ordering::SeqCst) => return Ok(()),
                            result => result?,
                        }
                    }
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        std::thread::park_timeout(Duration::from_millis(10));
                    }
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(error) => return Err(error),
                }
            }
            Ok(())
        });
        Self {
            base_url,
            calls,
            stop,
            worker: Some(worker),
        }
    }

    fn shutdown(&mut self) -> io::Result<()> {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            worker
                .join()
                .map_err(|_| io::Error::other("provider worker panicked"))??;
        }
        Ok(())
    }

    fn finish(mut self) {
        self.shutdown().expect("provider stops and joins");
    }
}

impl Drop for ScopedEmbeddingProvider {
    fn drop(&mut self) {
        if let Err(error) = self.shutdown() {
            if std::thread::panicking() {
                eprintln!("provider cleanup failed during unwind: {error}");
            } else {
                panic!("provider cleanup failed: {error}");
            }
        }
    }
}

fn serve_scoped_embedding(
    stream: &mut TcpStream,
    stop: &AtomicBool,
    calls: &AtomicUsize,
) -> io::Result<()> {
    // Explicit fixture limits reject bad framing rather than truncating a request.
    const MAX_HEADER: usize = 16 * 1024;
    const MAX_BODY: usize = 1024 * 1024;
    let deadline = Instant::now() + Duration::from_secs(2);
    let check = || {
        if stop.load(Ordering::SeqCst) {
            Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "provider stopped",
            ))
        } else if Instant::now() >= deadline {
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "provider request deadline",
            ))
        } else {
            Ok(())
        }
    };
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid provider request");
    let mut request = Vec::new();
    let mut framing = None;
    loop {
        check()?;
        let mut bytes = [0_u8; 4096];
        match stream.read(&mut bytes) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "short request",
                ))
            }
            Ok(n) => request.extend_from_slice(&bytes[..n]),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                std::thread::park_timeout(Duration::from_millis(10));
                continue;
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
        if framing.is_none() {
            if let Some(end) = request.windows(4).position(|bytes| bytes == b"\r\n\r\n") {
                if end + 4 > MAX_HEADER {
                    return Err(invalid());
                }
                let header = std::str::from_utf8(&request[..end]).map_err(|_| invalid())?;
                let mut lines = header.split("\r\n");
                if lines.next() != Some("POST /v1/embeddings HTTP/1.1") {
                    return Err(invalid());
                }
                let mut length = None;
                for line in lines {
                    let (name, value) = line.split_once(':').ok_or_else(invalid)?;
                    if name.eq_ignore_ascii_case("transfer-encoding") {
                        return Err(invalid());
                    }
                    if name.eq_ignore_ascii_case("content-length") {
                        if length.is_some() {
                            return Err(invalid());
                        }
                        length = Some(value.trim().parse::<usize>().map_err(|_| invalid())?);
                    }
                }
                let length = length.ok_or_else(invalid)?;
                if length > MAX_BODY {
                    return Err(invalid());
                }
                framing = Some((end + 4, end + 4 + length));
            } else if request.len() >= MAX_HEADER {
                return Err(invalid());
            }
        }
        if let Some((body, total)) = framing {
            if request.len() > total {
                return Err(invalid());
            }
            if request.len() == total {
                let value: Value =
                    serde_json::from_slice(&request[body..]).map_err(|_| invalid())?;
                let inputs: Vec<&str> = match &value["input"] {
                    Value::String(text) => vec![text.as_str()],
                    Value::Array(items) => items
                        .iter()
                        .map(Value::as_str)
                        .collect::<Option<Vec<_>>>()
                        .ok_or_else(invalid)?,
                    _ => return Err(invalid()),
                };
                let data: Vec<Value> = inputs.iter().enumerate().map(|(index, text)| {
                    json!({ "object": "embedding", "index": index,
                        "embedding": hylla_test_support::fixture_server::bag_of_words_vector(text, 16) })
                }).collect();
                let body = json!({ "object": "list", "data": data }).to_string();
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                calls.fetch_add(1, Ordering::SeqCst);
                let mut remaining = response.as_bytes();
                while !remaining.is_empty() {
                    check()?;
                    match stream.write(remaining) {
                        Ok(0) => {
                            return Err(io::Error::new(io::ErrorKind::WriteZero, "short reply"))
                        }
                        Ok(n) => remaining = &remaining[n..],
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                            std::thread::park_timeout(Duration::from_millis(10));
                        }
                        Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                        Err(error) => return Err(error),
                    }
                }
                return Ok(());
            }
        }
    }
}

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    hylla_config::push_shipped_defaults(&mut cascade).expect("shipped declarations");
    cascade
}

async fn settings(data: &Path, base: &str) -> SettingsDb {
    let path = Utf8PathBuf::from_path_buf(data.join("settings.db")).expect("settings path");
    let settings = SettingsDb::open(&path).await.expect("settings");
    settings
        .setting_set(
            "models.native",
            &json!({
                "model": "fx/bag-of-words", "embedding_dim": 16,
                "max_input_tokens": 8192, "tokenizer": "cl100k_base", "max_batch_tokens": 100000
            }),
        )
        .await
        .expect("model declaration");
    settings
        .setting_set(
            "providers.fx",
            &json!({
                "base_url": format!("{base}/v1"), "auth_mode": "none",
                "timeout_ms": 5000, "connect_timeout_ms": 5000
            }),
        )
        .await
        .expect("provider declaration");
    settings
        .board_recipients_set(&hylla_settings::BoardRecipients {
            default: vec!["planner".into()],
        })
        .await
        .expect("declared card recipient");
    settings
        .board_search_set(&hylla_settings::BoardSearchSettings {
            embeddings: true,
            embedding_model: Some("native".into()),
            similarity_threshold: Some(-1.0),
            keyword_weight: 1.0,
            vector_weight: 1.0,
            search_deadline_ms: Some(5000),
        })
        .await
        .expect("search declaration");
    settings
}

async fn indexed(data: &Path) -> WorkGraph {
    let path = Utf8PathBuf::from_path_buf(data.join("work.db")).expect("work path");
    WorkGraph::open_at(&path, &cascade())
        .await
        .expect("work graph")
        .with_vectors(&cascade(), NonZeroU32::new(16).unwrap())
        .await
        .expect("declared vector index")
}

async fn vector_ids(work: &WorkGraph) -> Vec<hylla_model::NodeId> {
    work.storage()
        .vector()
        .expect("vector capability")
        .top_k(&[1.0; 16], NonZeroU32::new(10).unwrap(), None)
        .await
        .expect("read actual vectors")
        .into_iter()
        .map(|hit| hit.id)
        .collect()
}

async fn search(app: &RealApp, mode: &str) -> Value {
    app.run_async_with(
        "const [mode, done] = arguments;
         window.__TAURI_INTERNALS__.invoke('hylla_board_search', {
           request: { query: 'native', mode }
         }).then(value => done({ ok: true, value }))
           .catch(e => done({ ok: false, error: e instanceof Error
             ? { ...e, name: e.name, message: e.message, stack: e.stack, cause: e.cause }
             : e }));",
        json!([mode]),
    )
    .await
}

async fn show_card(app: &RealApp, id: &str) {
    app.until_ok(
        "the saved card's real panel",
        Duration::from_secs(20),
        &format!(
            "const done = arguments[arguments.length - 1];
             const id = {};
             const panel = document.querySelector('[data-testid=kanban-card-detail]');
             if (panel) {{ done({{ ok: panel.textContent.includes('native held batch') }}); return; }}
             const card = [...document.querySelectorAll('[data-board-card-id]')]
               .find(b => b.dataset.boardCardId === id);
             if (card) card.click();
             else {{
               const board = document.querySelector('[data-panel-id=board]');
               if (!board) document.querySelector('aside[data-folded=true] > button')?.click();
               else if (board.getAttribute('aria-pressed') === 'false') board.click();
             }}
             done({{ ok: false }});",
            serde_json::to_string(id).expect("id JSON")
        ),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens the real app: set HYLLA_REALAPP_BIN and HYLLA_REALAPP_SHOT_DIR, run with --run-ignored only"]
async fn real_app_saved_board_item_is_keyword_ready_before_vector_publication() {
    exercise(false).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens the real app: set HYLLA_REALAPP_BIN and HYLLA_REALAPP_SHOT_DIR, run with --run-ignored only"]
async fn real_app_orderly_quit_joins_held_board_publication() {
    exercise(true).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens the real app: set HYLLA_REALAPP_BIN and HYLLA_REALAPP_SHOT_DIR, run with --run-ignored only"]
async fn real_app_provider_failure_keeps_saved_board_words_and_shows_reason() {
    let bin = wdio_bin("real_app_board_embedding");
    let shots = std::path::PathBuf::from(
        std::env::var(SHOT_DIR_ENV).expect("declare a retained screenshot directory"),
    );
    assert!(
        shots.is_dir(),
        "screenshot directory must exist: {}",
        shots.display()
    );
    let data = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("disposable data");
    let provider = spawn_bag_of_words_embeddings_server(16, Some(1), "unused-refusal-marker");
    let _settings = settings(data.path(), &provider.base_url).await;
    let app = RealApp::launch(&bin, data.path()).await;
    let made = tokio::time::timeout(
        Duration::from_secs(5),
        app.run_async(
            "const done = arguments[arguments.length - 1];
             window.__TAURI_INTERNALS__.invoke('hylla_card_create', { request: {
               key: 'native-failed', title: 'native held batch',
               body: 'Native saved words survive a provider outage.',
               column: 'backlog', to: ['planner']
             }}).then(value => done({ ok: true, value }))
               .catch(error => done({ ok: false, error: String(error) }));",
        ),
    )
    .await
    .expect("provider failure must not hold up saving");
    assert_eq!(made["ok"], true, "{made}");
    let id = made["value"]["node_id"].as_str().expect("saved id");
    show_card(&app, id).await;
    let failed = app
        .until_ok(
            "persisted provider failure replaces pending on a real card read",
            Duration::from_secs(20),
            &format!(
                "const done = arguments[arguments.length - 1];
             const id = {};
             window.__TAURI_INTERNALS__.invoke('hylla_kanban_card', {{ cardId: id }})
               .then(value => {{
                 const report = value.embedding_warnings?.find(r => r.node_id === id);
                 done({{ ok: report?.failure?.kind === 'failed', value, report }});
               }})
               .catch(error => done({{ ok: false, error: String(error) }}));",
                serde_json::to_string(id).expect("id JSON")
            ),
        )
        .await;
    let reason = failed["report"]["failure"]["reason"]
        .as_str()
        .expect("provider failure reason");
    assert!(!reason.trim().is_empty(), "{failed}");
    assert!(
        provider.calls.load(std::sync::atomic::Ordering::SeqCst) > 0,
        "real consumer must reach the failing provider"
    );
    assert_eq!(
        failed["value"]["free_card"]["title"], "native held batch",
        "{failed}"
    );
    assert_eq!(
        failed["value"]["free_card"]["body"], "Native saved words survive a provider outage.",
        "{failed}"
    );
    let found = search(&app, "keyword").await;
    assert_eq!(found["ok"], true, "{found}");
    assert!(
        found["value"]["cards"]
            .as_array()
            .expect("keyword cards")
            .iter()
            .any(|card| card["id"] == id),
        "saved words remain keyword-searchable: {found}"
    );

    // A fresh panel must show the persisted failure, not the save's pending receipt.
    app.run_async(
        "const done = arguments[arguments.length - 1];
        document.querySelector('[data-testid=kanban-card-detail]')
          ?.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
        done(true);",
    )
    .await;
    app.until_ok(
        "card panel closes before the fresh read",
        Duration::from_secs(20),
        "const done = arguments[arguments.length - 1];
         done({ ok: !document.querySelector('[data-testid=kanban-card-detail]') });",
    )
    .await;
    show_card(&app, id).await;
    app.until_ok(
        "visible provider error and expanded reason",
        Duration::from_secs(20),
        &format!(
            "const done = arguments[arguments.length - 1];
             const panel = document.querySelector('[data-testid=kanban-card-detail]');
             const alert = panel?.querySelector('[role=alert][data-tone=error]');
             const details = alert?.querySelector('details');
             const summary = details?.querySelector('summary');
             if (!summary || summary.textContent.trim() !== 'Show meaning-search status') {{
               done({{ ok: false }}); return;
             }}
             if (!details.open) summary.click();
             alert.scrollIntoView({{ block: 'nearest' }});
             const item = [...details.querySelectorAll('li')]
               .find(li => li.textContent.trim() === {});
             done({{ ok: details.open && !!item && item.getClientRects().length > 0
               && alert.getClientRects().length > 0,
               reason: item?.textContent }});",
            serde_json::to_string(reason).expect("reason JSON")
        ),
    )
    .await;
    app.screenshot(&shots.join("native-embedding-failed.png"))
        .await;
    drop(app.end().await);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens the real app: set HYLLA_REALAPP_BIN and HYLLA_REALAPP_SHOT_DIR, run with --run-ignored only"]
async fn real_app_held_declaration_warning_clears_without_losing_draft() {
    let bin = wdio_bin("real_app_board_embedding");
    let shots = std::path::PathBuf::from(
        std::env::var(SHOT_DIR_ENV).expect("declare a retained screenshot directory"),
    );
    assert!(
        shots.is_dir(),
        "screenshot directory must exist: {}",
        shots.display()
    );
    let data = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("disposable data");
    let provider = ScopedEmbeddingProvider::start();
    let settings = settings(data.path(), &provider.base_url).await;
    assert!(settings
        .setting_delete("models.native")
        .await
        .expect("missing model setup"));
    let app = RealApp::launch(&bin, data.path()).await;
    let made = tokio::time::timeout(
        Duration::from_secs(5),
        app.run_async(
            "const done = arguments[arguments.length - 1];
             window.__TAURI_INTERNALS__.invoke('hylla_card_create', { request: {
               key: 'native-repair', title: 'native held batch',
               body: 'Saved words remain while the declaration is repaired.',
               column: 'backlog', to: ['planner']
             }}).then(value => done({ ok: true, value }))
               .catch(error => done({ ok: false, error: String(error) }));",
        ),
    )
    .await
    .expect("missing model must not hold up saving");
    assert_eq!(made["ok"], true, "{made}");
    assert_eq!(
        made["value"]["embedding"]["failure"]["kind"], "declaration",
        "{made}"
    );
    let id = made["value"]["node_id"].as_str().expect("saved id");
    show_card(&app, id).await;
    let before = app
        .until_ok(
            "saved declaration failure on the held card",
            Duration::from_secs(20),
            &format!(
                "const done = arguments[arguments.length - 1];
                 window.__TAURI_INTERNALS__.invoke('hylla_kanban_card', {{ cardId: {} }})
                   .then(value => done({{ ok: value.embedding_warnings?.some(r =>
                     r.failure?.kind === 'declaration'), value }}))
                   .catch(error => done({{ ok: false, error: String(error) }}));",
                serde_json::to_string(id).expect("id JSON")
            ),
        )
        .await;
    app.until_ok(
        "visible declaration failure and unsent draft in the open panel",
        Duration::from_secs(20),
        "const done = arguments[arguments.length - 1];
         const panel = document.querySelector('[data-testid=kanban-card-detail]');
         const alert = panel?.querySelector('[role=alert][data-tone=error]');
         const details = alert?.querySelector('details');
         const box = panel?.querySelector('[data-testid=kanban-comment-form] textarea');
         if (!details || !box || !alert.textContent.includes('Meaning search is not ready')) {
           done({ ok: false }); return;
         }
         if (!details.open) details.querySelector('summary').click();
         const set = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set;
         set.call(box, 'Unsent native repair draft');
         box.dispatchEvent(new Event('input', { bubbles: true }));
         window.__nativeRepair = { panel, box, removed: false };
         const held = window.__nativeRepair;
         held.observer = new MutationObserver(records => {
           if (records.some(r => [...r.removedNodes].some(n => n === panel || n.contains(panel))))
             held.removed = true;
         });
         held.observer.observe(document.body, { childList: true, subtree: true });
         alert.scrollIntoView({ block: 'nearest' });
         done({ ok: alert.getClientRects().length > 0 && details.open });",
    )
    .await;
    app.until_ok(
        "the unsent draft remains after React handles input",
        Duration::from_secs(20),
        "const done = arguments[arguments.length - 1];
         const held = window.__nativeRepair;
         done({ ok: !!held && !held.removed && held.box.isConnected
           && held.box.value === 'Unsent native repair draft' });",
    )
    .await;
    let work = indexed(data.path()).await;
    let node_id = work
        .id_for(hylla_work::WorkNodeKind::Card, "native-repair")
        .expect("id");
    let saved = work
        .node_version(&node_id)
        .await
        .expect("saved content version");
    assert!(
        !vector_ids(&work).await.contains(&node_id),
        "missing declaration cannot publish a vector"
    );
    assert_eq!(provider.calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    app.screenshot(&shots.join("native-declaration-held-before.png"))
        .await;

    let repaired = app
        .run_async(
            "const done = arguments[arguments.length - 1];
         window.__TAURI_INTERNALS__.invoke('hylla_model_settings_upsert', {
           setting: { algo_id: 'native', setting: {
             model: 'fx/bag-of-words', embedding_dim: 16,
             max_input_tokens: 8192, tokenizer: 'cl100k_base', max_batch_tokens: 100000
           } }, createOnly: true
         }).then(() => done({ ok: true }))
           .catch(error => done({ ok: false, error: String(error) }));",
        )
        .await;
    assert_eq!(repaired["ok"], true, "{repaired}");
    // Only the normal reader cadence may clear this held panel's warning.
    app.until_ok(
        "normal poll clears the warning on the same panel and preserves its draft",
        Duration::from_secs(20),
        "const done = arguments[arguments.length - 1];
         const held = window.__nativeRepair;
         const panel = document.querySelector('[data-testid=kanban-card-detail]');
         const box = panel?.querySelector('[data-testid=kanban-comment-form] textarea');
         done({ ok: !!held && !held.removed && panel === held.panel && box === held.box
           && box.value === 'Unsent native repair draft'
           && !panel.textContent.includes('Meaning search is not ready'),
           removed: held?.removed, draft: box?.value, text: panel?.textContent });",
    )
    .await;
    assert!(
        provider.calls.load(std::sync::atomic::Ordering::SeqCst) > 0,
        "the actual worker must call the external loopback provider without search or manual drain"
    );
    assert!(
        vector_ids(&work).await.contains(&node_id),
        "warning clearance requires a durable vector"
    );
    assert_eq!(
        work.node_version(&node_id)
            .await
            .expect("unchanged saved version"),
        saved
    );
    let after = app
        .run_async_with(
            "const [id, done] = arguments;
         window.__TAURI_INTERNALS__.invoke('hylla_kanban_card', { cardId: id })
           .then(value => done({ ok: true, value }))
           .catch(error => done({ ok: false, error: String(error) }));",
            json!([id]),
        )
        .await;
    assert_eq!(after["ok"], true, "{after}");
    assert_eq!(
        after["value"]["free_card"]["version"],
        before["value"]["free_card"]["version"]
    );
    assert_eq!(
        after["value"]["free_card"]["body"],
        before["value"]["free_card"]["body"]
    );
    assert_eq!(
        after["value"]["free_card"]["comments"],
        before["value"]["free_card"]["comments"]
    );
    assert!(
        after["value"]
            .get("embedding_warnings")
            .is_none_or(|warnings| { warnings.as_array().is_some_and(Vec::is_empty) }),
        "{after}"
    );
    app.screenshot(&shots.join("native-declaration-held-after.png"))
        .await;
    app.run_async(
        "const done = arguments[arguments.length - 1];
         window.__nativeRepair.observer.disconnect(); done(true);",
    )
    .await;
    drop(app.end().await);
    provider.finish();
}

async fn exercise(quit: bool) {
    let bin = wdio_bin("real_app_board_embedding");
    let shots = std::path::PathBuf::from(
        std::env::var(SHOT_DIR_ENV).expect("declare a retained screenshot directory"),
    );
    assert!(
        shots.is_dir(),
        "screenshot directory must exist: {}",
        shots.display()
    );
    let data = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("disposable data");
    let hold = EmbedHold::on("native held batch");
    let provider =
        spawn_bag_of_words_embeddings_server_holding(16, "provider-refuses", hold.clone());
    let settings = settings(data.path(), &provider.base_url).await;
    let mut app = RealApp::launch(&bin, data.path()).await;
    // A provider-gated completion, not a sleep, discriminates queued save from synchronous embedding.
    let admitted_at = std::time::Instant::now();
    let made = tokio::time::timeout(
        Duration::from_secs(5),
        app.run_async(
            "const done = arguments[arguments.length - 1];
             window.__TAURI_INTERNALS__.invoke('hylla_card_create', { request: {
               key: 'native-held', title: 'native held batch', body: 'Saved before meaning is ready.',
               column: 'backlog', to: ['planner']
             }}).then(value => done({ ok: true, value }))
               .catch(e => done({ ok: false, error: e instanceof Error
             ? { ...e, name: e.name, message: e.message, stack: e.stack, cause: e.cause }
             : e }));",
        ),
    )
    .await
    .expect("save must answer while provider remains held");
    assert_eq!(made["ok"], true, "{made}");
    assert_eq!(
        made["value"]["embedding"]["failure"]["kind"], "pending",
        "{made}"
    );
    let id = made["value"]["node_id"].as_str().expect("saved id");
    assert!(
        tokio::task::spawn_blocking({
            let hold = hold.clone();
            move || hold.wait_held(Duration::from_secs(5))
        })
        .await
        .expect("observe provider"),
        "real consumer must reach provider"
    );
    let work = indexed(data.path()).await;
    let node = work
        .node(
            &work
                .id_for(hylla_work::WorkNodeKind::Card, "native-held")
                .expect("id"),
        )
        .await
        .expect("durable saved card");
    assert!(
        !vector_ids(&work).await.contains(&node.id),
        "held content has no vector"
    );
    let pending = search(&app, "keyword").await;
    assert_eq!(pending["ok"], true, "{pending}");
    assert_eq!(
        pending["value"]["filtered"]["not_yet_embedded"], 1,
        "{pending}"
    );
    assert_eq!(pending["value"]["cards"][0]["id"], id, "{pending}");
    show_card(&app, id).await;
    app.until_ok(
        "visible pending status",
        Duration::from_secs(20),
        "const done = arguments[arguments.length - 1];
         const panel = document.querySelector('[data-testid=kanban-card-detail]');
         done({ ok: [...(panel?.querySelectorAll('[role=status]') ?? [])]
           .some(s => s.textContent.includes('Meaning search is not ready')) });",
    )
    .await;
    app.screenshot(&shots.join(if quit {
        "native-quit-pending.png"
    } else {
        "native-embedding-pending.png"
    }))
    .await;

    if quit {
        app.native_input(
            &data.path().join("quit-input.json"),
            json!({ "kind": "quit_menu_item" }),
        )
        .await;
        app.until_ok(
            "native quit confirmation",
            Duration::from_secs(20),
            "const done = arguments[arguments.length - 1];
             const button = [...document.querySelectorAll('[role=alertdialog] button')]
               .find(b => b.textContent.trim() === 'Quit');
             if (!button) { done({ ok: false }); return; }
             setTimeout(() => button.click(), 0); done({ ok: true });",
        )
        .await;
        // Closed admission proves the quit reached the drain before the responsiveness probe.
        app.until_ok("quit closes native request admission", Duration::from_secs(5),
            "const done = arguments[arguments.length - 1];
             window.__TAURI_INTERNALS__.invoke('hylla_board_search', { request: {} })
               .then(() => done({ ok: false }))
               .catch(e => done({ ok: String(e?.error ?? e).includes('shutting down'), error: e }));").await;
        let responsive = app
            .run_async(
                "const done = arguments[arguments.length - 1]; setTimeout(() => done(true), 0);",
            )
            .await;
        let premature = !app.app.alive();
        let held_for = admitted_at.elapsed();
        hold.release();
        assert!(
            held_for < Duration::from_secs(5),
            "provider timeout must not release the control: {held_for:?}"
        );
        assert_eq!(
            responsive, true,
            "event loop remains responsive during drain"
        );
        assert!(
            !premature,
            "orderly exit must not abandon the admitted provider batch"
        );
        tokio::time::timeout(Duration::from_secs(30), async {
            while app.app.alive() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("owned app completes orderly exit");
        // LaunchServices owns the child, so the harness cannot observe its exit status.
        println!("{}", app.app.exit_report());
        assert!(
            vector_ids(&work).await.contains(&node.id),
            "exit waits for durable vector"
        );
        // Taking the job immediately discriminates released ownership from waiting out its lease.
        let identity = settings.board_embedding_identity().await.expect("identity");
        let declaration =
            hylla_storage::WorkEmbeddingDeclarationId::parse(identity.declaration_digest())
                .expect("digest");
        let scope = hylla_model::ArtifactRef::new("hylla.work", "main").expect("scope");
        let job = work
            .storage()
            .admit_work_embedding_job(&scope, &declaration)
            .await
            .expect("job");
        let path = Utf8PathBuf::from_path_buf(data.path().join("work.db")).expect("path");
        let control = hylla_work::open_sqlite_at(&path, &cascade())
            .await
            .expect("control connection");
        control.ensure_work_receipt_schema().await.expect("schema");
        let now = i64::try_from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_millis(),
        )
        .expect("timestamp");
        let fence = control
            .claim_work_embedding_job(
                &job.uuid,
                "11111111-1111-4111-8111-111111111111",
                hylla_storage::WorkEmbeddingJobLease {
                    now_ms: now,
                    lease_until_ms: now + 5000,
                },
            )
            .await
            .expect("orderly quit released durable ownership");
        control
            .release_work_embedding_job(&fence, now)
            .await
            .expect("release control");
        drop(app);
    } else {
        let held_for = admitted_at.elapsed();
        hold.release();
        assert!(
            held_for < Duration::from_secs(5),
            "provider timeout must not release the control: {held_for:?}"
        );
        app.until_ok(
            "meaning readiness reaches zero",
            Duration::from_secs(20),
            "const done = arguments[arguments.length - 1];
             window.__TAURI_INTERNALS__.invoke('hylla_board_search', {
               request: { query: 'native', mode: 'keyword' }
             }).then(value => done({ ok: value.filtered.not_yet_embedded === 0, value }))
               .catch(e => done({ ok: false, error: e instanceof Error
             ? { ...e, name: e.name, message: e.message, stack: e.stack, cause: e.cause }
             : e }));",
        )
        .await;
        assert!(
            vector_ids(&work).await.contains(&node.id),
            "ready means actual vector publication"
        );
        let ready = search(&app, "vector").await;
        assert_eq!(ready["ok"], true, "{ready}");
        assert_eq!(ready["value"]["cards"][0]["id"], id, "{ready}");
        // Reopen through the board so the screenshot shows a fresh card read, not a stale panel.
        app.run_async(
            "const done = arguments[arguments.length - 1];
            document.querySelector('[data-testid=kanban-card-detail]')
              ?.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
            done(true);",
        )
        .await;
        show_card(&app, id).await;
        app.until_ok(
            "pending warning cleared on fresh card read",
            Duration::from_secs(20),
            "const done = arguments[arguments.length - 1];
             const panel = document.querySelector('[data-testid=kanban-card-detail]');
             done({ ok: !!panel && !panel.textContent.includes('Meaning search is not ready') });",
        )
        .await;
        app.screenshot(&shots.join("native-embedding-ready.png"))
            .await;
        drop(app.end().await);
    }
}
