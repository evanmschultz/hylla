//! Opt-in desktop/owned-simulator rendezvous. The caller drives the phone UI.
//! A stored comment proves the write route, not that the phone rendered the card.
//! Capture and inspect that phone screen separately before accepting the UI.
//!
//! Required non-secret fixtures: HYLLA_PHONE_SMOKE_UDID,
//! HYLLA_PHONE_SMOKE_SIMULATOR_NAME, HYLLA_PHONE_SMOKE_DEVICE_LABEL,
//! HYLLA_PHONE_SMOKE_CARD_KEY,
//! HYLLA_PHONE_SMOKE_COMMENT, and the existing HYLLA_REALAPP_BIN.
//! Optional: HYLLA_PHONE_SMOKE_EXTRA_CARDS, cards seeded in this run's own
//! work.db before launch, then one more a second while the phone is used.
//! The simulator must already be booted under its tooling-owned cas-sim name.
//! Never supply a pairing link or credentials through these variables.

#![cfg(target_os = "macos")]

mod real_app;

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use camino::Utf8PathBuf;
use hylla_config::Cascade;
use hylla_settings::SettingsDb;
use hylla_work::{Author, DeclaredColumns, NewCard, WorkEdgeKind, WorkGraph, WorkNodeKind};
use real_app::RealApp;
use serde_json::{json, Value};

fn fixture(name: &str) -> String {
    let value = std::env::var(name).unwrap_or_else(|_| panic!("required fixture missing: {name}"));
    assert!(!value.trim().is_empty(), "required fixture blank: {name}");
    value
}

/// Only the fresh run's observed match code is stored here, never the pairing link.
struct Acknowledgement(std::path::PathBuf);

impl Drop for Acknowledgement {
    fn drop(&mut self) {
        match std::fs::remove_file(&self.0) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => eprintln!("phone smoke acknowledgement cleanup failed: {e}"),
        }
    }
}

impl Acknowledgement {
    async fn require_match(&self, expected: &str) {
        assert!(
            !expected.is_empty(),
            "pending request must have a match code"
        );
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            match std::fs::symlink_metadata(&self.0) {
                Ok(metadata) => {
                    assert!(
                        metadata.file_type().is_file(),
                        "acknowledgement must be a regular file"
                    );
                    let observed =
                        std::fs::read_to_string(&self.0).expect("read observed phone code");
                    assert!(
                        observed.trim() == expected,
                        "phone match code differs; nothing approved"
                    );
                    return;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => panic!("cannot inspect acknowledgement; nothing approved"),
            }
            assert!(
                Instant::now() < deadline,
                "phone match code was not acknowledged; nothing approved"
            );
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }
}

// Native output is never included in errors: pbcopy receives the one-time link.
async fn simctl(args: &[&str], input: Option<String>) -> Vec<u8> {
    let mut child = Command::new("/usr/bin/xcrun")
        .arg("simctl")
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("start scoped simctl command");
    let mut stdout = child.stdout.take().expect("simctl stdout");
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.read_to_end(&mut bytes).map(|_| bytes)
    });
    let writer = input.map(|input| {
        let mut stdin = child.stdin.take().expect("simctl stdin");
        std::thread::spawn(move || stdin.write_all(input.as_bytes()))
    });
    let deadline = Instant::now() + Duration::from_secs(15);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            other => {
                child.kill().expect("stop timed-out scoped simctl command");
                child.wait().expect("reap scoped simctl command");
                // The child is reaped before reporting a timeout or a wait error.
                drop(other);
                panic!("scoped simctl command did not finish within its bound");
            }
        }
    };
    let output = reader
        .join()
        .expect("simctl reader")
        .expect("read simctl output");
    if let Some(writer) = writer {
        writer
            .join()
            .expect("simctl writer")
            .expect("write simctl stdin");
    }
    assert!(status.success(), "scoped simctl command failed");
    output
}

async fn owned_simulator(udid: &str, expected_name: &str) {
    let bytes = simctl(&["list", "devices", "--json"], None).await;
    let listed: Value = serde_json::from_slice(&bytes).expect("simctl device-list JSON");
    let devices = listed["devices"]
        .as_object()
        .expect("simctl devices by runtime");
    let found: Vec<_> = devices
        .values()
        .flat_map(|v| v.as_array().expect("runtime devices"))
        .filter(|v| {
            v["udid"]
                .as_str()
                .is_some_and(|id| id.eq_ignore_ascii_case(udid))
        })
        .collect();
    assert_eq!(found.len(), 1, "explicit simulator UDID must resolve once");
    let device = found[0];
    let name = device["name"].as_str().expect("simulator name");
    assert_eq!(
        name, expected_name,
        "explicit owned simulator name must match"
    );
    let owner = name
        .strip_prefix("cas-sim-")
        .and_then(|rest| rest.rsplit_once('-'));
    assert!(
        owner.is_some_and(|(job, pid)| !job.is_empty()
            && job
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            && pid.parse::<u32>().is_ok_and(|pid| pid > 0)),
        "refuse a simulator not named by the owned cas-sim tooling"
    );
    assert_eq!(
        device["state"].as_str(),
        Some("Booted"),
        "owned simulator must be booted"
    );
    assert_eq!(
        device["isAvailable"].as_bool(),
        Some(true),
        "owned simulator must be available"
    );
}

// Return only the requested projection. PairingView also contains a fresh secret
// and must never be used as an assertion payload or diagnostic.
async fn invoke(app: &RealApp, command: &str, args: Value, projection: &str) -> Value {
    let script = format!(
        r"
const [command, args] = arguments;
const done = arguments[arguments.length - 1];
window.__TAURI_INTERNALS__.invoke(command, args)
  .then(value => done({{ok: true, result: {projection}}}))
  .catch(() => done({{ok: false}}));"
    );
    let answer = app.run_async_with(&script, json!([command, args])).await;
    assert_eq!(
        answer["ok"].as_bool(),
        Some(true),
        "phone smoke IPC command failed: {command}"
    );
    answer["result"].clone()
}

/// The columns the extra cards are spread over: the shipped board's own.
const SEED_COLUMNS: [&str; 4] = ["backlog", "ready", "running", "done"];

/// How many cards beyond the smoke card the board holds: the optional
/// `HYLLA_PHONE_SMOKE_EXTRA_CARDS`, so the phone is checked on a board of a
/// working size, not one card. Absent, none.
fn extra_cards() -> usize {
    match std::env::var("HYLLA_PHONE_SMOKE_EXTRA_CARDS") {
        Err(_) => 0,
        Ok(n) => n
            .trim()
            .parse()
            .expect("HYLLA_PHONE_SMOKE_EXTRA_CARDS is a whole number"),
    }
}

/// One extra card, in the shipped columns in turn.
async fn seed_card(graph: &WorkGraph, i: usize) -> hylla_work::WorkNode {
    graph
        .create_card(
            NewCard {
                key: format!("phone-smoke-extra-{i}"),
                author: Author::new("orchestrator").expect("agent"),
                title: format!("Board card {i}, a title of a usual length"),
                column: SEED_COLUMNS[i % SEED_COLUMNS.len()].into(),
                body: format!("Card {i} of the owned phone smoke board."),
                to: Vec::new(),
            },
            &DeclaredColumns::new(SEED_COLUMNS).expect("columns"),
        )
        .await
        .expect("seed extra card")
}

/// `n` cards in this run's own work.db, written before the app opens it.
/// Every tenth is a sub-card of the card nine before it, so parents with
/// sub-cards are drawn too.
async fn seed_board(graph: &WorkGraph, n: usize) {
    let mut made = Vec::with_capacity(n);
    for i in 0..n {
        let card = seed_card(graph, i).await;
        if i % 10 == 9 {
            graph
                .reparent_card(
                    &card,
                    Some(&made[i - 9]),
                    hylla_work::ChangeLine {
                        author: Author::new("orchestrator").expect("agent"),
                        body: "Put under another card.".into(),
                        change: hylla_work::BoardChange::Reparented {
                            from: None,
                            to: Some(made[i - 9].clone()),
                        },
                        to: Vec::new(),
                    },
                )
                .await
                .expect("seed sub-card");
        }
        made.push(card.id);
    }
}

#[tokio::test]
#[ignore = "requires an explicitly owned booted simulator, phone UI driver, and HYLLA_REALAPP_BIN"]
async fn real_app_phone_comment_reaches_the_owned_desktop() {
    let bin = fixture(real_app::BIN_ENV);
    let udid = fixture("HYLLA_PHONE_SMOKE_UDID");
    assert!(
        uuid::Uuid::parse_str(&udid).is_ok(),
        "explicit simulator UDID must be a UUID"
    );
    let label = fixture("HYLLA_PHONE_SMOKE_DEVICE_LABEL");
    let key = fixture("HYLLA_PHONE_SMOKE_CARD_KEY");
    let comment = fixture("HYLLA_PHONE_SMOKE_COMMENT");
    let simulator_name = fixture("HYLLA_PHONE_SMOKE_SIMULATOR_NAME");
    let acknowledgement = std::path::PathBuf::from(fixture("HYLLA_PHONE_SMOKE_ACK_PATH"));
    assert!(
        acknowledgement.is_absolute(),
        "acknowledgement path must be absolute"
    );
    let parent = acknowledgement
        .parent()
        .expect("acknowledgement parent")
        .canonicalize()
        .expect("existing session scratchpad");
    assert!(
        parent.ends_with("scratchpad"),
        "acknowledgement belongs in session scratchpad"
    );
    match std::fs::symlink_metadata(&acknowledgement) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        _ => panic!("acknowledgement path must be absent at start"),
    }
    let acknowledgement = Acknowledgement(acknowledgement);
    owned_simulator(&udid, &simulator_name).await;

    let data = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("fresh owned data");
    let mut cascade = Cascade::new();
    hylla_config::push_shipped_defaults(&mut cascade).expect("shipped definitions");
    let work_path = Utf8PathBuf::from_path_buf(data.path().join("work.db")).expect("work path");
    let graph = std::sync::Arc::new(
        WorkGraph::open_at(&work_path, &cascade)
            .await
            .expect("owned work graph"),
    );
    let card = graph
        .create_card(
            NewCard {
                key: key.clone(),
                author: Author::new(hylla_work::DEVELOPER).expect("person"),
                title: "Owned phone smoke card".into(),
                column: "backlog".into(),
                body: "Open this card on the owned phone and send the exact smoke comment.".into(),
                to: Vec::new(),
            },
            &DeclaredColumns::new(["backlog"]).expect("columns"),
        )
        .await
        .expect("seed owned card");
    let extra = extra_cards();
    seed_board(&graph, extra).await;
    let settings_path =
        Utf8PathBuf::from_path_buf(data.path().join("settings.db")).expect("settings path");
    let settings = SettingsDb::open(&settings_path)
        .await
        .expect("owned settings");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("choose owned link port");
    let address = listener.local_addr().expect("owned link address");
    let mut link = hylla_settings::shipped_phone_link().expect("shipped phone declaration");
    link.enabled = true;
    link.listen = Some(address.to_string());
    // The real phone starts the whole app, whose initial settings reads also
    // cross this allowlist. A board-only list would refuse that normal startup.
    link.commands =
        hylla_settings::shipped_full_app_commands().expect("whole-app command declaration");
    settings
        .phone_link_set(&link)
        .await
        .expect("declare owned loopback link");
    drop(settings);
    drop(listener);

    let app = RealApp::launch(&bin, data.path()).await;
    // With a seeded board, one more card a second while the phone is used,
    // as agents write all day: the phone is seen reading a busy board.
    let busy = (extra > 0).then(|| {
        let graph = std::sync::Arc::clone(&graph);
        tokio::spawn(async move {
            // Stopped by `abort` when the run ends.
            let mut i = extra;
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                seed_card(&graph, i).await;
                i += 1;
            }
        })
    });
    // RealApp bounds each IPC request; phase deadlines bound the polling loops.
    // Do not cancel a simctl future while it still owns a child process.
    {
        invoke(
            &app,
            "remote_pairing_offering",
            json!({"shown": true}),
            "value",
        )
        .await;
        let board = invoke(
            &app,
            "hylla_kanban_board",
            json!({}),
            "value.free_cards.map(c => c.id)",
        )
        .await;
        assert!(
            board
                .as_array()
                .expect("desktop board")
                .iter()
                .any(|id| id.as_str() == Some(card.id.to_string().as_str())),
            "owned seeded card must be on the desktop board"
        );
        let offered = invoke(
            &app,
            "remote_pairing_show",
            json!({}),
            "value.state === 'on' ? value.link : null",
        )
        .await;
        let secret = offered
            .as_str()
            .expect("owned pairing must be on")
            .to_owned();
        // Recheck immediately before the only clipboard write. Never use `booted`
        // or the host clipboard, and never pass the secret as an argument.
        owned_simulator(&udid, &simulator_name).await;
        simctl(&["pbcopy", &udid], Some(secret)).await;
        drop(offered);

        let request_deadline = Instant::now() + Duration::from_secs(120);
        let request = loop {
            let requests = invoke(&app, "remote_pair_requests", json!({}), "value").await;
            let all = requests.as_array().expect("pair requests");
            assert!(
                all.iter()
                    .all(|r| r["label"].as_str() == Some(label.as_str())),
                "unexpected phone requested enrollment; nothing approved"
            );
            assert!(
                all.len() <= 1,
                "ambiguous phone enrollment; nothing approved"
            );
            if let Some(request) = all.first() {
                break request.clone();
            }
            assert!(
                Instant::now() < request_deadline,
                "owned phone did not request pairing"
            );
            tokio::time::sleep(Duration::from_millis(250)).await;
        };
        let id = request["id"].as_str().expect("pair request id");
        let fingerprint = request["fingerprint"].as_str().expect("phone fingerprint");
        assert!(!fingerprint.is_empty(), "phone fingerprint required");
        // The parent reads the owned phone screenshot before writing its code.
        acknowledgement
            .require_match(request["code"].as_str().expect("pending match code"))
            .await;
        let devices = invoke(
            &app,
            "remote_pairing_decide",
            json!({"id": id, "allow": true}),
            "value.devices",
        )
        .await;
        assert!(
            devices
                .as_array()
                .expect("enrolled devices")
                .iter()
                .any(|d| d["label"].as_str() == Some(label.as_str())
                    && d["fingerprint"].as_str() == Some(fingerprint)),
            "matching test phone was not enrolled"
        );

        let comment_deadline = Instant::now() + Duration::from_secs(120);
        loop {
            let head = graph.head().await.expect("read real work database");
            let stored = head.node(&card.id).expect("seeded card still exists");
            assert_eq!(head.key(&card.id).expect("card key"), key);
            assert_eq!(stored.column.as_deref(), Some("backlog"));
            let mut matching = Vec::new();
            for id in head.sources_into(&card.id, WorkEdgeKind::On) {
                let node = head.node(&id).expect("thread node");
                if node.kind == WorkNodeKind::Comment && node.body == comment {
                    assert_eq!(
                        node.author.as_str(),
                        hylla_work::DEVELOPER,
                        "phone writes as person"
                    );
                    matching.push(id);
                }
            }
            assert!(matching.len() <= 1, "duplicate phone comment");
            if let Some(comment_id) = matching.first() {
                let shown = invoke(
                    &app,
                    "hylla_kanban_card",
                    json!({"cardId": card.id.to_string()}),
                    "value.free_card",
                )
                .await;
                assert_eq!(shown["id"].as_str(), Some(card.id.to_string().as_str()));
                assert!(
                    shown["comments"]
                        .as_array()
                        .expect("desktop thread")
                        .iter()
                        .any(|c| c["id"].as_str() == Some(comment_id.to_string().as_str())),
                    "desktop must show the same durable phone comment"
                );
                break;
            }
            assert!(
                Instant::now() < comment_deadline,
                "expected phone comment did not reach seeded card"
            );
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }
    if let Some(busy) = busy {
        busy.abort();
    }
    drop(app.end().await);
}
