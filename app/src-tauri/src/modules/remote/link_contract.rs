//! The phone's TypeScript link client against the REAL desktop `/rpc`. This
//! test serves the desktop, pairs a phone with the phone's own sealed client,
//! and relays the webview's `link_*` commands to that client over a loopback
//! WebSocket; the spec it runs, `src/lib/remote/desktopContract.desktop-link.test.ts`,
//! holds the desktop to the same answers `FakeDesktop` is held to, so the fake
//! the phone's unit specs rest on cannot drift from the desktop unseen. A
//! second spec, `src/mobile/boardCache.desktop-link.test.ts`, runs a whole
//! board session over the same link: answers read in parts, and what the
//! phone keeps afterwards.
//!
//! It lives in the crate because the terminals it opens need what only the
//! crate's own tests reach: the in-process session daemon and the id store.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use futures_util::{SinkExt, StreamExt};
use hylla_config::{Cascade, Layer};
use hylla_remote_link::client::{PinnedDesktop, SealedClient};
use hylla_remote_link::handshake::StaticKeypair;
use hylla_remote_link::link::PairingLink;
use hylla_remote_link::record::Inbound;
use serde_json::json;
use tauri::Manager;
use tempfile::NamedTempFile;
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use tokio_tungstenite::tungstenite::Message;

use super::{
    decide_pair_request, pair_requests, start_if_declared, LinkStore, LinkTtls, PairDecided,
};
use crate::modules::pty::{test_support, PtyState};

/// What the contract run and the board session start; anything else they call
/// must be refused.
const COMMANDS: &str = "plugin:event|listen,plugin:event|unlisten,remote_sessions,\
     remote_pty_attach,pty_open,pty_write,pty_resize,pty_close,\
     get_launch_dir,phone_push_register,hylla_card_create,hylla_card_comment,\
     hylla_kanban_board_mark,hylla_board_sync_settings,hylla_kanban_board_since,\
     hylla_kanban_card,hylla_draft_get,hylla_draft_save,hylla_draft_clear";

/// Small, so the board session's answers are each read in several parts.
const PART_BYTES: &str = "8192";

/// The desktop's own terminal the contract attaches to. Above any id the id
/// store hands `pty_open`, so the two never meet.
const DESKTOP_PTY: u32 = 9_301;

/// What `get_launch_dir` answers: `FakeDesktop`'s launch directory.
const LAUNCH_DIR: &str = "/work";

/// Bounds the whole vitest run, so a hung link fails with what it printed.
const SPEC_BOUND: Duration = Duration::from_secs(180);

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::from_pairs(
        [
            ("HYLLA_REMOTE_TERMINAL__BIND", "127.0.0.1:0"),
            ("HYLLA_REMOTE_TERMINAL__ORIGINS", "tauri://localhost"),
            ("HYLLA_REMOTE_TERMINAL__REPLAY_RING_BYTES", "65536"),
            ("HYLLA_REMOTE_TERMINAL__BROADCAST_CHUNKS", "64"),
            ("HYLLA_REMOTE_TERMINAL__OSC_SELECTORS", "0,2,8"),
            ("HYLLA_REMOTE_TERMINAL__OSC_MAX_BYTES", "4096"),
            ("HYLLA_REMOTE_TERMINAL__REPLY_HOLD_MAX", "64"),
            ("HYLLA_REMOTE_TERMINAL__TYPING_HOLD_MS", "400"),
            ("HYLLA_REMOTE_TERMINAL__TYPING_WAIT_LIMIT_MS", "10000"),
            ("HYLLA_REMOTE_TERMINAL__TYPING_QUEUE_MAX", "256"),
            ("HYLLA_REMOTE_TERMINAL__REPAINT_HOLD_MS", "100"),
            ("HYLLA_REMOTE_TERMINAL__REPAINT_WAIT_LIMIT_MS", "2000"),
            ("HYLLA_REMOTE_TERMINAL__COMMANDS", COMMANDS),
            ("HYLLA_REMOTE_TERMINAL__OUTBOUND_FRAMES", "256"),
            ("HYLLA_REMOTE_TERMINAL__MAX_FRAME_BYTES", "4194304"),
            ("HYLLA_REMOTE_TERMINAL__REPLY_PART_BYTES", PART_BYTES),
            ("HYLLA_REMOTE_TERMINAL__HELD_REPLY_BYTES", "67108864"),
            ("HYLLA_REMOTE_TERMINAL__BOARD_START_WAIT_MS", "60000"),
            ("HYLLA_REMOTE_TERMINAL__HELD_REPLY_IDLE_MS", "60000"),
            ("HYLLA_REMOTE_TERMINAL__CONCURRENT_CALLS", "8"),
            ("HYLLA_REMOTE_TERMINAL__PENDING_HANDSHAKES", "8"),
            ("HYLLA_REMOTE_TERMINAL__HANDSHAKES_PER_SOURCE", "64"),
            ("HYLLA_REMOTE_TERMINAL__HANDSHAKE_WINDOW_SECS", "60"),
            ("HYLLA_REMOTE_TERMINAL__FAILED_AUTHS_BEFORE_REVOKE", "3"),
            ("HYLLA_REMOTE_TERMINAL__RECORD_BUCKETS", "64,256,1024,65519"),
            ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_TICK_MS", "1"),
            ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_CHAFF_MIN_MS", "2"),
            ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_CHAFF_MAX_MS", "5"),
            ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_RECORD_BYTES", "256"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned())),
    ));
    cascade
}

/// Everything the contract's commands read from the app, as the running app
/// manages it: terminals, workspaces, the fanout a phone views through, the
/// launch directory and the settings store push tokens land in.
async fn desktop_app(root: &Path) -> tauri::App<tauri::test::MockRuntime> {
    let mut link = hylla_settings::shipped_phone_link().expect("the seed parses");
    link.tuning.replay_ring_bytes = 65_536;
    link.tuning.broadcast_chunks = 64;
    let bounds = crate::phone_link::FanoutBounds::default();
    bounds.follow(Some(&link));
    let app = tauri::test::mock_builder()
        .manage(PtyState::default())
        .manage(crate::modules::workspace::WorkspaceRegistry::default())
        .manage(bounds)
        .manage(crate::LaunchDir(Mutex::new(Some(LAUNCH_DIR.to_owned()))))
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .expect("the mock app builds");
    let (state, _storage) = crate::hylla::test_state(root).await;
    app.manage(state);
    app
}

/// What the native side tells the webview, as `link_commands.rs` shapes it.
fn said(value: serde_json::Value) -> Message {
    Message::text(value.to_string())
}

/// One webview link: RESUME the paired phone on the path the webview opened,
/// then carry app frames both ways until either side ends it.
#[expect(
    clippy::result_large_err,
    reason = "the handshake callback's error type is tungstenite's, not ours"
)]
async fn relay(tcp: TcpStream, desktop: PinnedDesktop, phone: Arc<StaticKeypair>) {
    let mut path = String::new();
    let accepted = tokio_tungstenite::accept_hdr_async(tcp, |req: &Request, resp: Response| {
        req.uri().path().clone_into(&mut path);
        Ok(resp)
    })
    .await;
    let Ok(mut webview) = accepted else {
        return;
    };
    let mut sealed = match SealedClient::resume(&desktop, &phone, &path).await {
        Ok(sealed) => sealed,
        Err(e) => {
            let refused = said(json!({"kind": "unreachable", "message": e.to_string()}));
            // The webview may already be gone; there is nobody left to tell.
            let _ = webview.send(refused).await;
            return;
        }
    };
    // As `link_open` answers: the bound the desktop sealed in ADMIT.
    let opened = json!({"kind": "open", "max_frame": sealed.bounds().max_frame});
    if webview.send(said(opened)).await.is_err() {
        return;
    }
    loop {
        tokio::select! {
            from_phone = webview.next() => match from_phone {
                Some(Ok(Message::Binary(frame))) => {
                    if let Err(e) = sealed.send(&frame).await {
                        let _ = webview.send(said(json!({"kind": "error", "message": e.to_string()}))).await;
                        return;
                    }
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                // `link_close`, or a webview that went away: the phone ends the link.
                _ => {
                    let _ = sealed.close(1000, "").await;
                    return;
                }
            },
            from_desktop = sealed.recv() => {
                let end = match from_desktop {
                    Ok(Inbound::Frame(frame)) => {
                        if webview.send(Message::binary(frame)).await.is_err() {
                            return;
                        }
                        continue;
                    }
                    Ok(Inbound::Close { code, reason }) => {
                        json!({"kind": "close", "code": code, "reason": reason})
                    }
                    Err(e) => json!({"kind": "error", "message": e.to_string()}),
                };
                let _ = webview.send(said(end)).await;
                return;
            }
        }
    }
}

async fn bridge(listener: TcpListener, desktop: PinnedDesktop, phone: Arc<StaticKeypair>) {
    while let Ok((tcp, _)) = listener.accept().await {
        tokio::spawn(relay(tcp, desktop.clone(), phone.clone()));
    }
}

fn app_dir() -> PathBuf {
    Path::new(hylla_config::source_root::test_package_dir_str())
        .parent()
        .expect("the Tauri crate sits in app/")
        .to_path_buf()
}

/// Points both of `command`'s output streams at `log` through ONE open file
/// description, so neither stream's writes land over the other's.
fn logged(command: &mut Command, log: &NamedTempFile) {
    let file = log.as_file();
    command
        .stdout(file.try_clone().expect("the log, for stdout"))
        .stderr(file.try_clone().expect("the log, for stderr"));
}

/// Runs the gated spec against `bridge`; its exit status and everything it
/// printed.
async fn spec(bridge: &str) -> (bool, String) {
    let app = app_dir();
    let vitest = app.join("node_modules/.bin/vitest");
    assert!(
        vitest.is_file(),
        "{} is missing: this tier runs the phone's TypeScript client, so run \
         `pnpm install --frozen-lockfile` in app/ first",
        vitest.display()
    );
    let log = NamedTempFile::new().expect("a log file");
    let mut command = Command::new(&vitest);
    command
        .args([
            "run",
            "--project",
            "desktop-link",
            "--allowOnly=false",
            // No worker count: the project runs its files one at a time by its
            // own `fileParallelism: false`; a `--maxWorkers` loses to its config.
            "--pool=forks",
        ])
        .current_dir(&app)
        .env("HYLLA_DESKTOP_RPC_BRIDGE", bridge)
        // Plain text, so the pass count below is read rather than colour codes.
        .env("NO_COLOR", "1")
        .stdin(Stdio::null());
    logged(&mut command, &log);
    let mut child = command.spawn().expect("vitest starts");
    let until = Instant::now() + SPEC_BOUND;
    let status = loop {
        if let Some(status) = child.try_wait().expect("vitest's status") {
            break Some(status);
        }
        if Instant::now() >= until {
            // Killed so the test ends; the log still says how far it got.
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    let printed = std::fs::read_to_string(log.path()).expect("the vitest log");
    (status.is_some_and(|s| s.success()), printed)
}

/// A child writing to both streams leaves both in the log: two handles each
/// at offset zero would write the second stream over the first.
#[test]
fn both_streams_of_the_spec_reach_its_log() {
    let log = NamedTempFile::new().expect("a log file");
    let mut command = Command::new("/bin/sh");
    command.args(["-c", "printf 'from stdout\\n'; printf 'from stderr\\n' >&2"]);
    logged(&mut command, &log);
    let status = command.status().expect("sh runs");

    let printed = std::fs::read_to_string(log.path()).expect("the log");
    assert!(status.success());
    assert_eq!(printed, "from stdout\nfrom stderr\n");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_phone_link_client_gets_from_the_real_desktop_what_the_fake_desktop_answers() {
    let _fresh = super::testing::fresh();
    let dir = tempfile::tempdir().expect("a temp dir");
    let ttls = LinkTtls {
        offer: Duration::from_secs(600),
        device: Duration::from_secs(3600),
    };
    let app = desktop_app(dir.path()).await;
    // The card the contract's drafts are written on (`DRAFT_CARD` in
    // `desktopContract.test-support.ts`).
    crate::hylla::test_runner_work(dir.path())
        .await
        .create_card(
            hylla_fe_api::NewCard {
                key: "contract-draft".to_owned(),
                author: hylla_fe_api::Author::new("planner").expect("author"),
                title: "Contract draft".to_owned(),
                column: "ready".to_owned(),
                body: "its words".to_owned(),
                to: Vec::new(),
            },
            &hylla_fe_api::DeclaredColumns::new(["ready"]).expect("columns"),
        )
        .await
        .expect("the contract's card");
    // A terminal the desktop opened, for the phone to attach to.
    let _shared = test_support::spawn(
        DESKTOP_PTY,
        portable_pty::CommandBuilder::new("/bin/cat"),
        tauri::ipc::Channel::new(|_| Ok(())),
    );
    let server = start_if_declared(
        &cascade(),
        LinkStore::load_or_create_at(dir.path(), ttls).expect("the link store"),
        app.handle(),
    )
    .await
    .expect("a declared bind starts")
    .expect("a declared bind yields a server");

    let link = PairingLink::parse(&server.pairing(SystemTime::now()).expect("a pairing").link())
        .expect("the shown link is v2");
    let phone = Arc::new(StaticKeypair::generate().expect("a phone key"));
    let mut waiting = SealedClient::pair(&link, &phone, "contract phone", "/rpc")
        .await
        .expect("the genuine pairing admits it to wait");
    let asked = pair_requests();
    assert_eq!(
        decide_pair_request(&asked[0].id, true)
            .await
            .expect("the phone is waiting"),
        PairDecided::Paired
    );
    tokio::time::timeout(Duration::from_secs(10), waiting.owner_answer())
        .await
        .expect("the answer in time")
        .expect("the owner's Allow");

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a loopback port");
    let at = listener.local_addr().expect("the bridge address");
    let relaying = tokio::spawn(bridge(listener, waiting.pinned(), phone));

    let (passed, printed) = spec(&format!("ws://{at}")).await;
    relaying.abort();
    drop(server);
    assert!(passed, "the desktop-link spec failed:\n{printed}");
    // A run that selected nothing exits 0 too; only a counted pass is one:
    // the contract, and the board session (`boardCache.desktop-link.test.ts`).
    assert!(
        printed.contains("Tests  2 passed (2)"),
        "the desktop-link specs did not run exactly two passing tests:\n{printed}"
    );
}
