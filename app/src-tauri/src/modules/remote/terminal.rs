//! The authenticated session surface (SESSIONS, ATTACH, output, input).

use super::link::{Incoming, LinkDown, SealedSocket};
use super::presence;
use super::server::Revocation;
use super::share::{self, Holder, Live, SessionLimits};
use crate::modules::pty::fanout::{Delivery, Replay};
use crate::modules::pty::{desktop_sessions, remote_attach};

const TAG_INPUT: u8 = 0x00;
const TAG_ATTACH: u8 = 0x02;

const TAG_OUTPUT: u8 = 0x00;
const TAG_SIZE: u8 = 0x01;
const TAG_REPLAY: u8 = 0x02;
const TAG_SESSIONS: u8 = 0x03;
const REPLAY_BEGIN_COMPLETE: u8 = 0x00;
const REPLAY_BEGIN_TRUNCATED: u8 = 0x01;
const REPLAY_END: u8 = 0x02;

// Post-admission closes travel sealed to a proven phone, so each refusal may
// say what it is, unlike the uniform pre-admission 4000.
const CLOSE_UNKNOWN_SESSION: (u16, &str) = (4004, "unknown_session");
const CLOSE_SESSION_ENDED: (u16, &str) = (1001, "session_ended");
const CLOSE_UNSUPPORTED: (u16, &str) = (1003, "unsupported");
/// The viewer typed past the declared queue while held off. Ending the link
/// names the loss; dropping here would quietly lose keystrokes still arriving.
const CLOSE_INPUT_BACKLOG: (u16, &str) = (4007, "input_backlog");

/// `/ws` carries no device label; the path itself is what a refused phone is
/// told holds the session.
const WS_DEVICE: &str = "a /ws viewer";

/// This viewer as a typist. Attaching claims nothing: control follows whoever
/// types, so the claim happens per keystroke burst and the drop only clears
/// the floor this viewer itself last set.
struct Typist {
    id: u32,
    me: Holder,
}

impl Typist {
    /// Takes the connection this socket is already listed as present under, so
    /// a refusal names the same number the indicator shows.
    fn viewing(id: u32, connection: u64) -> Self {
        Self {
            id,
            me: Holder::of_connection(WS_DEVICE.to_owned(), connection, None),
        }
    }

    /// Asks for the session now and never waits here: the stream loop owns the
    /// waiting, so held-off keystrokes queue in the order they were typed while
    /// the desktop's output keeps flowing.
    fn typing(&self, hold: std::time::Duration) -> Result<(), share::Held> {
        share::claim(self.id, &self.me, hold)
    }
}

impl Drop for Typist {
    fn drop(&mut self) {
        share::release(self.id, self.me.connection);
    }
}

fn tagged(tag: u8, payload: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(1 + payload.len());
    frame.push(tag);
    frame.extend_from_slice(payload);
    frame
}

/// Output split so no frame passes the link's reassembly bound; the phone
/// concatenates Output frames, so the split is invisible to it.
async fn send_output(socket: &mut SealedSocket, bytes: &[u8]) -> Result<(), LinkDown> {
    let room = socket.max_frame() - 1;
    for chunk in bytes.chunks(room) {
        socket.send(&tagged(TAG_OUTPUT, chunk)).await?;
    }
    Ok(())
}

fn size_frame((cols, rows): (u16, u16)) -> Vec<u8> {
    tagged(
        TAG_SIZE,
        format!("{{\"cols\":{cols},\"rows\":{rows}}}").as_bytes(),
    )
}

/// Canonical decimal only, matching the client codec's encoder exactly.
fn parse_attach(frame: &[u8]) -> Option<u32> {
    let (&TAG_ATTACH, digits) = frame.split_first()? else {
        return None;
    };
    let canonical = matches!(digits, [b'0']) || matches!(digits, [b'1'..=b'9', ..]);
    if !canonical || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(digits).ok()?.parse().ok()
}

enum Next {
    Attach(u32),
    Refuse((u16, &'static str)),
    Closed,
    Gone,
}

async fn await_attach(socket: &mut SealedSocket, revocation: &mut Revocation) -> Next {
    let incoming = tokio::select! {
        ended = revocation.revoked() => return Next::Refuse(ended.close()),
        incoming = socket.recv() => incoming,
    };
    match incoming {
        Incoming::Frame(frame) => match parse_attach(&frame) {
            Some(id) => Next::Attach(id),
            None => Next::Refuse(CLOSE_UNKNOWN_SESSION),
        },
        Incoming::Unsupported => Next::Refuse(CLOSE_UNSUPPORTED),
        Incoming::Closed => Next::Closed,
        Incoming::Gone => Next::Gone,
    }
}

/// Replay-begin, the snapshot through a fresh sanitizer, Replay-end. The
/// returned sanitizer carries any string the snapshot left open into the live
/// stream that continues it.
async fn send_replay(
    socket: &mut SealedSocket,
    replay: &Replay,
    limits: &SessionLimits,
) -> Result<Live, LinkDown> {
    let clean = limits.replay(replay);
    let marker = if clean.truncated {
        REPLAY_BEGIN_TRUNCATED
    } else {
        REPLAY_BEGIN_COMPLETE
    };
    socket.send(&tagged(TAG_REPLAY, &[marker])).await?;
    send_output(socket, &clean.bytes).await?;
    socket.send(&tagged(TAG_REPLAY, &[REPLAY_END])).await?;
    Ok(clean.live)
}

pub(super) async fn serve_authenticated(
    mut socket: SealedSocket,
    limits: SessionLimits,
    mut revocation: Revocation,
) {
    let connection = share::next_connection();
    let (device_id, label) = revocation.device().unwrap_or_default();
    // Held for the whole serve, as `/rpc` holds its own: a viewer watching this
    // machine's terminals must reach the indicator, or the dot says nobody is
    // there while somebody is.
    let _present = presence::join(presence::LiveConnection {
        connection,
        device_id,
        label,
    });
    let sessions = match serde_json::to_vec(&desktop_sessions()) {
        Ok(json) => json,
        Err(e) => {
            log::error!("remote: SESSIONS did not serialize: {e}");
            return;
        }
    };
    if socket.send(&tagged(TAG_SESSIONS, &sessions)).await.is_err() {
        return;
    }
    let id = match await_attach(&mut socket, &mut revocation).await {
        Next::Attach(id) => id,
        Next::Refuse(code) => return socket.close(code).await,
        Next::Closed => return socket.finish().await,
        Next::Gone => return,
    };
    let Some(attach) = remote_attach(id) else {
        log::debug!("remote: ATTACH to id={id} refused, not a shared live session");
        return socket.close(CLOSE_UNKNOWN_SESSION).await;
    };
    let typist = Typist::viewing(id, connection);
    let (cols, rows) = attach.size;
    log::info!("remote: viewer attached to session id={id} at {cols}x{rows}");
    stream(socket, attach, &limits, &typist, &mut revocation).await;
    log::info!("remote: viewer detached from session id={id}");
}

/// Whether a held-off keystroke has waited past the declared limit. A wait of
/// exactly the limit is still permitted; the phone's `pastWaitLimit` says the
/// same, and a limit the two sides read differently ends the hold on one side
/// while the other is still holding the same keystroke.
fn past_wait_limit(waited: std::time::Duration, limit: std::time::Duration) -> bool {
    waited > limit
}

/// Painted into this viewer's stream only, never the PTY. CAN first, so a
/// control sequence the viewer's parser was part-way through ends before the
/// text; the holder's name is stripped of controls because a phone chose it.
/// No count: a queued frame is a keystroke or a whole paste, so any number
/// here would be wrong for one of them.
fn held_off_notice(held: &share::Held) -> Vec<u8> {
    const CAN: char = '\u{18}';
    let who: String = held
        .holder
        .device
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    let did = match held.why {
        share::HeldWhy::Typing => "is typing",
        share::HeldWhy::Opened => "just opened this terminal",
    };
    format!("{CAN}\r\n\x1b[31m[hylla] {who} {did}. Your typing was not sent.\x1b[0m\r\n")
        .into_bytes()
}

async fn stream(
    mut socket: SealedSocket,
    attach: crate::modules::pty::RemoteAttach,
    limits: &SessionLimits,
    typist: &Typist,
    revocation: &mut Revocation,
) {
    let crate::modules::pty::RemoteAttach {
        session,
        mut size,
        replay,
        mut subscriber,
    } = attach;
    if socket.send(&size_frame(size)).await.is_err() {
        return;
    }
    let Ok(mut sanitizer) = send_replay(&mut socket, &replay, limits).await else {
        return;
    };
    // While a repaint holds the terminal a row taller this viewer reads no
    // output, so it is never told of that passing size; its typing is still
    // taken, so a key never waits out the hold (DL-488 item 3).
    let mut repaint = limits.repaint(&session, &replay);
    drop(replay);
    // What the other side's burst held off, oldest first. `/ws` has no
    // read-only mode, so the viewer's keystrokes wait here and land themselves
    // rather than the link dying under someone who is typing. Two separate
    // bounds, each closing what the other cannot:
    // the declared wait limit bounds how long one keystroke is held, and the
    // declared queue bounds how much is held — `typing_queue_max` entries of
    // at most one reassembled frame each, which `RecordCodec::new`'s
    // `max_frame` fixes at the declared `max_frame_bytes` (hylla-remote-link
    // `src/record.rs`). A time bound alone bounds no bytes, since one held-off
    // second of paste is as large as the sender cares to make it.
    let queue_max = limits.typing_queue_max();
    let mut waiting: std::collections::VecDeque<Vec<u8>> = std::collections::VecDeque::new();
    let mut waited = std::time::Duration::ZERO;
    let mut retry_after: Option<std::time::Duration> = None;
    loop {
        // Only armed while something waits, so a quiet session parks on the
        // other two branches exactly as it did before.
        let resend = async {
            match retry_after {
                Some(after) => tokio::time::sleep(after).await,
                None => std::future::pending().await,
            }
        };
        let reading_output = repaint.is_none();
        let repainted = async {
            match repaint.as_mut() {
                Some(under_way) => under_way.finished().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            ended = revocation.revoked() => return socket.close(ended.close()).await,
            () = resend => retry_after = None,
            () = repainted => repaint = None,
            delivery = subscriber.recv(), if reading_output => match delivery {
                Some(Delivery::Output(chunk)) => {
                    // The desktop owns the size; a change shows up before the
                    // repaint output it caused, so the phone renders at it.
                    if let Some(now) = session.size() {
                        if now != size {
                            size = now;
                            if socket.send(&size_frame(size)).await.is_err() {
                                return;
                            }
                        }
                    }
                    let clean = sanitizer.clean(&chunk);
                    if send_output(&mut socket, &clean).await.is_err() {
                        return;
                    }
                }
                Some(Delivery::Resync(replay)) => match send_replay(&mut socket, &replay, limits).await {
                    Ok(fresh) => {
                        sanitizer = fresh;
                        repaint = limits.repaint(&session, &replay);
                    }
                    Err(LinkDown) => return,
                },
                None => return socket.close(CLOSE_SESSION_ENDED).await,
            },
            incoming = socket.recv() => match incoming {
                Incoming::Frame(frame) => match frame.split_first() {
                    Some((&TAG_INPUT, payload)) if !payload.is_empty() => {
                        if waiting.len() >= queue_max {
                            return socket.close(CLOSE_INPUT_BACKLOG).await;
                        }
                        waiting.push_back(payload.to_vec());
                    }
                    _ => return socket.close(CLOSE_UNSUPPORTED).await,
                },
                Incoming::Unsupported => return socket.close(CLOSE_UNSUPPORTED).await,
                // Detach only: the desktop session and its child are untouched.
                Incoming::Closed => return socket.finish().await,
                Incoming::Gone => return,
            },
        }
        // One at a time, oldest first: the queue is the only record of the
        // order this viewer typed in.
        while retry_after.is_none() {
            let Some(typed) = waiting.front() else { break };
            // A wheel step reads: it takes nothing and waits on nobody (DL-488).
            let claimed = if share::is_interaction(typed) {
                typist.typing(limits.typing_hold())
            } else {
                Ok(())
            };
            if let Err(held) = claimed {
                log::debug!("remote: input held off: {held}");
                waited += held.retry_after;
                if past_wait_limit(waited, limits.typing_wait_limit()) {
                    // Keystrokes held this long would land long after the
                    // viewer meant them, so they are dropped, the viewer is
                    // told on its own screen, and the terminal stays live —
                    // the same answer the `/rpc` phone gives.
                    let notice = held_off_notice(&held);
                    waiting.clear();
                    waited = std::time::Duration::ZERO;
                    if send_output(&mut socket, &notice).await.is_err() {
                        return;
                    }
                    break;
                }
                retry_after = Some(held.retry_after);
                break;
            }
            if let Err(e) = limits.write_input(&session, typed).await {
                log::debug!("remote: input to session id={} failed: {e}", session.id());
                return socket.close(CLOSE_SESSION_ENDED).await;
            }
            waiting.pop_front();
            waited = std::time::Duration::ZERO;
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use hylla_config::{Cascade, Layer};
    use portable_pty::CommandBuilder;
    use tauri::ipc::{Channel, InvokeResponseBody, Response};
    use tokio::sync::mpsc;

    use crate::modules::pty::test_support;
    use crate::modules::remote::testing::{self, Phone, Served};

    type Ws = Phone;
    type Bytes = Arc<Mutex<Vec<u8>>>;
    type RemoteServer = Served;

    const ORIGIN: &str = "tauri://localhost";

    fn contains(hay: &[u8], needle: &[u8]) -> usize {
        hay.windows(needle.len()).filter(|w| *w == needle).count()
    }

    async fn wait_for(what: &str, bytes: &Bytes, needle: &[u8], times: usize) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while contains(&bytes.lock().unwrap(), needle) < times {
            assert!(
                Instant::now() < deadline,
                "{what}: {:?} never appeared {times}x in {:?}",
                String::from_utf8_lossy(needle),
                String::from_utf8_lossy(&bytes.lock().unwrap())
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    async fn server() -> RemoteServer {
        server_with(&[]).await
    }

    /// `overrides` layer over the defaults below, so one key can be narrowed.
    async fn server_with(overrides: &[(&str, &str)]) -> RemoteServer {
        let mut cascade = Cascade::new();
        cascade.push(Layer::from_pairs(
            [
                ("HYLLA_REMOTE_TERMINAL__BIND", "127.0.0.1:0"),
                ("HYLLA_REMOTE_TERMINAL__ORIGINS", ORIGIN),
                ("HYLLA_REMOTE_TERMINAL__REPLAY_RING_BYTES", "1048576"),
                ("HYLLA_REMOTE_TERMINAL__BROADCAST_CHUNKS", "256"),
                (
                    "HYLLA_REMOTE_TERMINAL__OSC_SELECTORS",
                    "0,1,2,4,7,8,10,11,12,17,19,104,110,111,112,133",
                ),
                ("HYLLA_REMOTE_TERMINAL__OSC_MAX_BYTES", "65536"),
                ("HYLLA_REMOTE_TERMINAL__REPLY_HOLD_MAX", "256"),
                ("HYLLA_REMOTE_TERMINAL__COMMANDS", "pty_list_shells"),
                ("HYLLA_REMOTE_TERMINAL__OUTBOUND_FRAMES", "256"),
                ("HYLLA_REMOTE_TERMINAL__MAX_FRAME_BYTES", "4194304"),
                ("HYLLA_REMOTE_TERMINAL__REPLY_PART_BYTES", "262144"),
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
                ("HYLLA_REMOTE_TERMINAL__TYPING_HOLD_MS", "5000"),
                ("HYLLA_REMOTE_TERMINAL__TYPING_WAIT_LIMIT_MS", "10000"),
                ("HYLLA_REMOTE_TERMINAL__TYPING_QUEUE_MAX", "256"),
                ("HYLLA_REMOTE_TERMINAL__REPAINT_HOLD_MS", "50"),
                ("HYLLA_REMOTE_TERMINAL__REPAINT_WAIT_LIMIT_MS", "2000"),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned())),
        ));
        cascade.push(Layer::from_pairs(
            overrides
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
        ));
        testing::serve(&cascade, &crate::modules::remote::mock_app_handle())
            .await
            .expect("server starts")
            .expect("bind declared")
    }

    fn desktop_channel() -> (Channel<Response>, Bytes) {
        let sink: Bytes = Arc::default();
        let into = sink.clone();
        let channel = Channel::new(move |body| {
            if let InvokeResponseBody::Raw(bytes) = body {
                into.lock().unwrap().extend_from_slice(&bytes);
            }
            Ok(())
        });
        (channel, sink)
    }

    fn cat(id: u32) -> (test_support::Spawned, Bytes) {
        let (channel, sink) = desktop_channel();
        (
            test_support::spawn(id, CommandBuilder::new("/bin/cat"), channel),
            sink,
        )
    }

    async fn next_binary(ws: &mut Ws) -> Result<Vec<u8>, (u16, String)> {
        tokio::time::timeout(Duration::from_secs(10), ws.recv())
            .await
            .expect("no frame within 10 s")
    }

    /// PAIR then SESSIONS; returns the link and the SESSIONS JSON.
    async fn authed(server: &RemoteServer) -> (Ws, serde_json::Value) {
        let mut ws = Phone::pair(server, "/ws").await;
        let sessions = next_binary(&mut ws).await.expect("SESSIONS, not a close");
        assert_eq!(sessions[0], 0x03, "first post-admission frame is SESSIONS");
        let json = serde_json::from_slice(&sessions[1..]).expect("SESSIONS json");
        (ws, json)
    }

    async fn attach(ws: &mut Ws, id: u32) -> Result<(), (u16, String)> {
        let mut frame = vec![0x02];
        frame.extend(id.to_string().into_bytes());
        ws.send(&frame).await;
        let size = next_binary(ws).await?;
        assert_eq!(size, b"\x01{\"cols\":80,\"rows\":24}", "leading Size");
        assert_eq!(next_binary(ws).await?, [0x02, 0x00], "replay-begin");
        loop {
            match next_binary(ws).await?.as_slice() {
                [0x02, 0x02] => return Ok(()),
                [0x00, ..] => continue,
                other => panic!("frame inside replay: {other:?}"),
            }
        }
    }

    enum Cmd {
        Input(Vec<u8>),
        Close,
    }

    /// The typing half of a viewer whose reading half runs in its own task.
    struct Typist(mpsc::UnboundedSender<Cmd>);

    impl Typist {
        async fn send(&mut self, cmd: Cmd) -> Result<(), String> {
            self.0.send(cmd).map_err(|_| "the viewer ended".to_owned())
        }
    }

    /// Collects every Output payload the viewer receives; a sealed link has
    /// one codec for both directions, so the task also does the sending.
    fn collect_output(mut ws: Ws) -> (Typist, Bytes, tokio::task::JoinHandle<()>) {
        let (tx, mut commands) = mpsc::unbounded_channel();
        let out: Bytes = Arc::default();
        let into = out.clone();
        let task = tokio::spawn(async move {
            let mut driven = true;
            loop {
                tokio::select! {
                    frame = ws.recv() => match frame {
                        Ok(b) if b.first() == Some(&0x00) => {
                            into.lock().unwrap().extend_from_slice(&b[1..]);
                        }
                        Ok(_) => {}
                        Err(_) => return,
                    },
                    cmd = commands.recv(), if driven => match cmd {
                        Some(Cmd::Input(frame)) => ws.send(&frame).await,
                        Some(Cmd::Close) => return ws.close().await,
                        None => driven = false,
                    },
                }
            }
        });
        (Typist(tx), out, task)
    }

    fn input(bytes: &[u8]) -> Cmd {
        let mut frame = vec![0x00];
        frame.extend_from_slice(bytes);
        Cmd::Input(frame)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn phone_and_desktop_share_one_cat_pty_through_the_sanitized_absorbing_path() {
        let _fresh = testing::fresh();
        const ID: u32 = 4242;
        let (pty, desktop) = cat(ID);
        let server = server().await;

        let (mut ws, sessions) = authed(&server).await;
        assert!(
            sessions
                .as_array()
                .expect("array")
                .iter()
                .any(|s| s["id"] == ID && s["cols"] == 80 && s["rows"] == 24),
            "SESSIONS lists the cat session: {sessions}"
        );
        attach(&mut ws, ID).await.expect("attached");
        let (mut tx, phone, reader) = collect_output(ws);

        // Line-discipline echo plus cat's own copy: twice on each side.
        tx.send(input(b"hi\n")).await.expect("input");
        wait_for("desktop sees phone input", &desktop, b"hi\r\n", 2).await;
        wait_for("phone sees its own input", &phone, b"hi\r\n", 2).await;

        test_support::desktop_write(ID, b"from-desktop\n").expect("desktop write");
        wait_for("phone sees desktop input", &phone, b"from-desktop\r\n", 2).await;

        tx.send(input(b"a\x1b[24;80Rb\n")).await.expect("cpr input");
        tx.send(input(b"cpr-done\n")).await.expect("marker input");
        wait_for("desktop caught up", &desktop, b"cpr-done\r\n", 2).await;

        test_support::desktop_write(ID, b"\x1b]52;c;aGk=\x07Z\nend-marker\n")
            .expect("osc 52 write");
        wait_for(
            "desktop sees OSC 52 from cat",
            &desktop,
            b"\x1b]52;c;aGk=\x07Z",
            1,
        )
        .await;
        wait_for("phone caught up", &phone, b"end-marker\r\n", 2).await;

        tx.send(Cmd::Close).await.expect("close");
        drop(tx);
        tokio::time::timeout(Duration::from_secs(10), reader)
            .await
            .expect("viewer stream ends after close")
            .expect("reader task");
        tokio::time::sleep(Duration::from_millis(200)).await;
        let alive_after_detach = pty.alive();
        test_support::desktop_write(ID, b"still-here\n").expect("desktop write after detach");
        wait_for("desktop still served", &desktop, b"still-here\r\n", 2).await;

        let desktop = desktop.lock().unwrap().clone();
        let phone = phone.lock().unwrap().clone();
        assert_eq!(
            (
                contains(&desktop, b"ab\r\n"),
                contains(&desktop, b"24;80R"),
                contains(&phone, b"\x1b]52"),
                contains(&phone, b"\x07Z"),
                alive_after_detach,
            ),
            (2, 0, 0, 0, true),
            "CPR reached the PTY / OSC 52 reached the phone / child died on detach\ndesktop {:?}\nphone {:?}",
            String::from_utf8_lossy(&desktop),
            String::from_utf8_lossy(&phone),
        );
        drop(pty);
    }

    fn listed(sessions: &serde_json::Value, id: u32) -> bool {
        sessions
            .as_array()
            .expect("SESSIONS is an array")
            .iter()
            .any(|s| s["id"] == id)
    }

    /// No terminal is a phone's own (DL-645 item 1): every paired phone sees
    /// every terminal and may attach it, and an id no terminal has is refused
    /// as unknown.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn every_paired_phone_lists_and_attaches_every_terminal() {
        let _fresh = testing::fresh();
        const ID: u32 = 4343;
        let server = server().await;
        let (channel, _sink) = desktop_channel();
        let pty = test_support::spawn(ID, CommandBuilder::new("/bin/cat"), channel);

        let (mut first, first_sessions) = authed(&server).await;
        let (mut second, second_sessions) = authed(&server).await;
        let (mut third, _) = authed(&server).await;
        let first_attach = attach(&mut first, ID).await;
        let second_attach = attach(&mut second, ID).await;
        let unknown = attach(&mut third, ID + 1).await;

        assert_eq!(
            (
                listed(&first_sessions, ID),
                listed(&second_sessions, ID),
                first_attach,
                second_attach,
                unknown,
                pty.alive(),
            ),
            (
                true,
                true,
                Ok(()),
                Ok(()),
                Err((4004, "unknown_session".to_owned())),
                true
            ),
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn declared_session_limits_govern_the_live_phone_path() {
        let _fresh = testing::fresh();
        const ID: u32 = 4444;
        let (pty, desktop) = cat(ID);
        let server = server_with(&[
            ("HYLLA_REMOTE_TERMINAL__OSC_SELECTORS", "52"),
            ("HYLLA_REMOTE_TERMINAL__REPLY_HOLD_MAX", "3"),
        ])
        .await;
        let (mut ws, _) = authed(&server).await;
        attach(&mut ws, ID).await.expect("attached");
        let (mut tx, phone, _reader) = collect_output(ws);

        // Past the declared hold, a CPR-shaped reply is typing and reaches cat.
        tx.send(input(b"\x1b[24;80R|held\n")).await.expect("input");
        wait_for("desktop sees the unabsorbed reply", &desktop, b"|held", 2).await;

        test_support::desktop_write(ID, b"\x1b]52;c;aGk=\x07\x1b]8;;u\x07osc-done\n")
            .expect("osc write");
        wait_for("phone caught up", &phone, b"osc-done", 2).await;

        let desktop = desktop.lock().unwrap().clone();
        let phone = phone.lock().unwrap().clone();
        assert_eq!(
            (
                contains(&desktop, b"24;80R") > 0,
                contains(&phone, b"\x1b]52;c;aGk=\x07"),
                contains(&phone, b"\x1b]8;;u"),
            ),
            // The tty echoes ESC as ^[, so only cat's copy is a raw OSC.
            (true, 1, 0),
            "desktop {:?}\nphone {:?}",
            String::from_utf8_lossy(&desktop),
            String::from_utf8_lossy(&phone),
        );
        drop(pty);
    }

    /// A startup DA1 query is answered and stripped by the production reader,
    /// so neither side ever sees it raw. It must be the session's FIRST output:
    /// the reader answers only at startup, so echo is off and the query waits
    /// for a line written after the phone attached.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_phone_reads_what_the_production_pty_reader_filtered() {
        let _fresh = testing::fresh();
        const ID: u32 = 4545;
        let dir = tempfile::tempdir().expect("tempdir");
        let ready = dir.path().join("ready");
        let mut cmd = CommandBuilder::new("/bin/sh");
        cmd.args([
            "-c",
            "stty -echo; : > \"$READY\"; read _go; printf '\\033[c'; echo da-done",
        ]);
        cmd.env("READY", &ready);
        let (channel, desktop) = desktop_channel();
        let pty = test_support::spawn(ID, cmd, channel);
        let server = server().await;
        let (mut ws, _) = authed(&server).await;
        attach(&mut ws, ID).await.expect("attached");
        let (_tx, phone, _reader) = collect_output(ws);

        let deadline = Instant::now() + Duration::from_secs(10);
        while !ready.exists() {
            assert!(Instant::now() < deadline, "shell never turned echo off");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        test_support::desktop_write(ID, b"go\n").expect("desktop write");
        wait_for("desktop caught up", &desktop, b"da-done\r\n", 1).await;
        wait_for("phone caught up", &phone, b"da-done\r\n", 1).await;

        let desktop = desktop.lock().unwrap().clone();
        let phone = phone.lock().unwrap().clone();
        assert_eq!(
            (contains(&desktop, b"\x1b[c"), contains(&phone, b"\x1b[c")),
            (0, 0),
            "desktop {:?}\nphone {:?}",
            String::from_utf8_lossy(&desktop),
            String::from_utf8_lossy(&phone),
        );
        drop(pty);
    }

    /// Two `/ws` viewers are both live on one session; the second's keystrokes
    /// wait out the first's burst rather than being refused, and land after.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_second_ws_viewer_attaches_and_its_input_waits_out_the_first() {
        let _fresh = testing::fresh();
        const ID: u32 = 4343;
        let (pty, desktop) = cat(ID);
        let server = server_with(&[("HYLLA_REMOTE_TERMINAL__TYPING_HOLD_MS", "150")]).await;

        let (mut first, _) = authed(&server).await;
        attach(&mut first, ID)
            .await
            .expect("the first viewer attaches");

        let (mut second, _) = authed(&server).await;
        let both_attached = attach(&mut second, ID).await;

        let (mut stranger, _) = authed(&server).await;
        let unknown = attach(&mut stranger, 999_999).await;

        let (mut one, _one_out, one_task) = collect_output(first);
        let (mut two, _two_out, two_task) = collect_output(second);
        one.send(input(b"from-first\n")).await.expect("first types");
        wait_for(
            "the first viewer's input lands",
            &desktop,
            b"from-first\r\n",
            2,
        )
        .await;
        two.send(input(b"from-second\n"))
            .await
            .expect("second types");
        wait_for(
            "the second viewer waits out the first, then lands",
            &desktop,
            b"from-second\r\n",
            2,
        )
        .await;

        let screen = desktop.lock().unwrap().clone();
        assert_eq!(
            (
                both_attached,
                unknown,
                contains(&screen, b"from-second\r\n")
            ),
            (Ok(()), Err((4004, "unknown_session".to_owned())), 2),
            "desktop {:?}",
            String::from_utf8_lossy(&screen),
        );
        drop(one);
        drop(two);
        one_task.abort();
        two_task.abort();
        drop(pty);
    }

    /// The ruling's other half on `/ws`: a burst the other side holds off is
    /// QUEUED, not refused, so the viewer keeps seeing the shell while it
    /// waits and its keystrokes land in the order they were typed.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_held_off_ws_burst_keeps_seeing_output_and_lands_in_order() {
        let _fresh = testing::fresh();
        const ID: u32 = 4747;
        let (pty, desktop) = cat(ID);
        let server = server_with(&[
            ("HYLLA_REMOTE_TERMINAL__TYPING_HOLD_MS", "3000"),
            ("HYLLA_REMOTE_TERMINAL__TYPING_WAIT_LIMIT_MS", "10000"),
        ])
        .await;

        let (mut first, _) = authed(&server).await;
        attach(&mut first, ID).await.expect("the first attaches");
        let (mut second, _) = authed(&server).await;
        attach(&mut second, ID).await.expect("the second attaches");
        let (mut one, _one_out, one_task) = collect_output(first);
        let (mut two, two_out, two_task) = collect_output(second);

        one.send(input(b"from-first\n")).await.expect("first types");
        wait_for(
            "the first viewer's input lands",
            &desktop,
            b"from-first\r\n",
            2,
        )
        .await;

        for line in [&b"burst-a\n"[..], b"burst-b\n", b"burst-c\n"] {
            two.send(input(line)).await.expect("the second types");
        }
        // Within the 3 s hold, so it is only visible if the wait does not stall
        // the reader; a closed link would never deliver it at all.
        test_support::desktop_write(ID, b"still-talking\n").expect("desktop write");
        wait_for(
            "the held viewer still sees the shell",
            &two_out,
            b"still-talking\r\n",
            1,
        )
        .await;
        let held = desktop.lock().unwrap().clone();

        wait_for("the burst lands", &desktop, b"burst-c\r\n", 2).await;
        let screen = desktop.lock().unwrap().clone();
        let at = |needle: &[u8]| screen.windows(needle.len()).position(|w| w == needle);

        assert_eq!(
            (
                contains(&held, b"burst-a\r\n"),
                at(b"burst-a") < at(b"burst-b"),
                at(b"burst-b") < at(b"burst-c"),
            ),
            (0, true, true),
            "held {:?}\nscreen {:?}",
            String::from_utf8_lossy(&held),
            String::from_utf8_lossy(&screen),
        );
        drop(one);
        drop(two);
        one_task.abort();
        two_task.abort();
        drop(pty);
    }

    /// Bounded, so a presence list that never moves fails with what it held.
    async fn presence_settles(want: usize) -> Vec<super::super::presence::LiveConnection> {
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            let now = super::super::presence::live();
            if now.len() == want || Instant::now() >= until {
                return now;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// The indicator is a privacy light. A viewer watching this machine's
    /// terminals over `/ws` while the dot says nobody is there is worse than no
    /// dot at all, and `/rpc` alone joining is exactly that hole.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_ws_viewer_is_on_the_link_for_as_long_as_it_is_served() {
        let _fresh = testing::fresh();
        let server = server().await;
        assert_eq!(presence_settles(0).await, Vec::new(), "nothing before");

        let (ws, _) = authed(&server).await;
        let during = presence_settles(1).await;
        drop(ws);
        let after = presence_settles(0).await;

        let row = during.first().cloned().expect("one viewer is listed");
        assert_eq!(
            (
                during.len(),
                row.connection > 0,
                row.device_id.is_empty(),
                after.len(),
            ),
            (1, true, false, 0),
            "{during:?}"
        );
    }

    /// The three points the phone asserts of its own `pastWaitLimit`: the two
    /// sides bound the same keystroke's hold, so they must agree at equality.
    #[test]
    fn a_hold_of_exactly_the_declared_limit_is_permitted_and_one_past_it_is_not() {
        let limit = Duration::from_millis(10_000);
        assert_eq!(
            (
                super::past_wait_limit(Duration::from_millis(9_999), limit),
                super::past_wait_limit(limit, limit),
                super::past_wait_limit(Duration::from_millis(10_001), limit),
            ),
            (false, false, true)
        );
    }

    /// The notice says what the holder did: an opener's hold is no typing.
    #[test]
    fn a_held_off_notice_says_typing_only_when_someone_typed() {
        let held = |why| super::share::Held {
            id: 1,
            holder: super::share::Holder {
                device: "iPad".to_owned(),
                connection: 4,
                key: "phone-1".to_owned(),
            },
            retry_after: Duration::from_millis(100),
            why,
        };
        let said = |why| String::from_utf8(super::held_off_notice(&held(why))).expect("utf-8");
        assert_eq!(
            (
                said(super::share::HeldWhy::Typing).contains("iPad is typing."),
                said(super::share::HeldWhy::Opened).contains("iPad just opened this terminal."),
                said(super::share::HeldWhy::Opened).contains("is typing"),
            ),
            (true, true, false),
        );
    }

    /// A pause leaves enrolment standing; told `rejected`, the phone reports
    /// itself unpaired and its user pairs again for nothing.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn pausing_closes_the_viewer_as_paused_and_never_as_revoked() {
        let _fresh = testing::fresh();
        const ID: u32 = 4848;
        let (pty, _desktop) = cat(ID);
        let server = server().await;
        let (mut ws, _) = authed(&server).await;
        attach(&mut ws, ID).await.expect("the viewer attaches");

        server.set_paused(true);
        let closed = next_binary(&mut ws).await.expect_err("the pause closes it");

        // Not 4000 `rejected`, which is what a revoked device is told.
        assert_eq!(closed, (4006, "desktop_paused".to_owned()));
        drop(pty);
    }

    /// Past the declared wait the held keystrokes are dropped and the viewer
    /// is told on its own screen; the terminal is never ended under it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_viewer_held_past_the_wait_limit_is_told_and_stays_live() {
        let _fresh = testing::fresh();
        const ID: u32 = 5050;
        let (pty, desktop) = cat(ID);
        let server = server_with(&[
            ("HYLLA_REMOTE_TERMINAL__TYPING_HOLD_MS", "30000"),
            ("HYLLA_REMOTE_TERMINAL__TYPING_WAIT_LIMIT_MS", "1000"),
        ])
        .await;
        let (mut ws, _) = authed(&server).await;
        attach(&mut ws, ID).await.expect("the viewer attaches");
        let (mut tx, phone, reader) = collect_output(ws);
        // The desktop's own keystroke holds the viewer off for longer than
        // the declared wait.
        super::share::typed_locally(ID).expect("the desktop types");

        tx.send(input(b"held-x\n")).await.expect("the viewer types");
        wait_for(
            "the viewer is told",
            &phone,
            b"Your typing was not sent.",
            1,
        )
        .await;

        super::share::release(ID, super::super::share::DESKTOP_CONNECTION);
        tx.send(input(b"after\n"))
            .await
            .expect("the viewer types again");
        wait_for("the terminal is still live", &desktop, b"after\r\n", 2).await;

        let screen = desktop.lock().unwrap().clone();
        assert_eq!(
            (contains(&screen, b"held-x"), reader.is_finished()),
            (0, false),
            "desktop {:?}",
            String::from_utf8_lossy(&screen),
        );
        drop(tx);
        reader.abort();
        drop(pty);
    }

    /// DL-488 on `/ws`: a wheel step is reading, so it neither waits out the
    /// desktop's typing nor takes the terminal from it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_ws_viewers_wheel_step_lands_at_once_and_takes_nothing() {
        let _fresh = testing::fresh();
        const ID: u32 = 5151;
        let (pty, desktop) = cat(ID);
        let server = server_with(&[
            ("HYLLA_REMOTE_TERMINAL__TYPING_HOLD_MS", "30000"),
            ("HYLLA_REMOTE_TERMINAL__TYPING_WAIT_LIMIT_MS", "60000"),
        ])
        .await;
        let (mut ws, _) = authed(&server).await;
        attach(&mut ws, ID).await.expect("the viewer attaches");
        let (mut tx, _phone, reader) = collect_output(ws);
        // The desktop is mid-burst for the next 30 s.
        super::share::typed_locally(ID).expect("the desktop types");

        tx.send(input(b"\x1b[<64;7;3M"))
            .await
            .expect("the viewer scrolls");
        wait_for("the wheel step lands", &desktop, b"<64;7;3M", 1).await;
        let owner = super::share::owner_of(ID).and_then(|o| o.owner);

        assert_eq!(
            owner.map(|o| o.connection),
            Some(super::super::share::DESKTOP_CONNECTION)
        );
        drop(tx);
        reader.abort();
        super::share::release(ID, super::super::share::DESKTOP_CONNECTION);
        drop(pty);
    }

    /// Every frame one `/ws` viewer receives, in order, read as fast as they
    /// arrive; a sealed link has one codec for both directions, so the same
    /// task sends what the viewer types.
    struct Frames {
        seen: Arc<Mutex<Vec<Vec<u8>>>>,
        typed: mpsc::UnboundedSender<Vec<u8>>,
        reader: tokio::task::JoinHandle<()>,
    }

    impl Frames {
        /// Sends ATTACH for `id` and keeps every frame after it.
        async fn attach(mut ws: Ws, id: u32) -> Self {
            let mut frame = vec![0x02];
            frame.extend(id.to_string().into_bytes());
            ws.send(&frame).await;
            let seen: Arc<Mutex<Vec<Vec<u8>>>> = Arc::default();
            let into = seen.clone();
            let (typed, mut keys) = mpsc::unbounded_channel::<Vec<u8>>();
            let reader = tokio::spawn(async move {
                loop {
                    tokio::select! {
                        frame = ws.recv() => match frame {
                            Ok(frame) => into.lock().unwrap().push(frame),
                            Err(_) => return,
                        },
                        Some(key) = keys.recv() => ws.send(&key).await,
                    }
                }
            });
            Self {
                seen,
                typed,
                reader,
            }
        }

        /// An Input frame, as the viewer's keyboard sends it.
        fn type_in(&self, bytes: &[u8]) {
            let mut frame = vec![super::TAG_INPUT];
            frame.extend_from_slice(bytes);
            self.typed.send(frame).expect("the viewer is live");
        }

        /// Every size the viewer was told, in order.
        fn sizes(&self) -> Vec<String> {
            self.seen
                .lock()
                .unwrap()
                .iter()
                .filter_map(|f| f.strip_prefix(&[super::TAG_SIZE]))
                .map(|size| String::from_utf8_lossy(size).into_owned())
                .collect()
        }

        fn output(&self) -> Vec<u8> {
            self.seen
                .lock()
                .unwrap()
                .iter()
                .filter_map(|f| f.strip_prefix(&[super::TAG_OUTPUT]))
                .flatten()
                .copied()
                .collect()
        }

        /// The marker of every replay-begin, in order.
        fn begins(&self) -> Vec<u8> {
            self.seen
                .lock()
                .unwrap()
                .iter()
                .filter_map(|f| match f.as_slice() {
                    [super::TAG_REPLAY, marker] if *marker != super::REPLAY_END => Some(*marker),
                    _ => None,
                })
                .collect()
        }

        fn ended_replays(&self) -> usize {
            let end = [super::TAG_REPLAY, super::REPLAY_END];
            self.seen
                .lock()
                .unwrap()
                .iter()
                .filter(|f| f.as_slice() == end)
                .count()
        }

        /// `false` once 10 s pass without it, so a missing frame fails the
        /// assertion that follows rather than hanging.
        async fn until(&self, done: impl Fn(&Self) -> bool) -> bool {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !done(self) {
                if Instant::now() >= deadline {
                    return false;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            true
        }
    }

    impl Drop for Frames {
        fn drop(&mut self) {
            self.reader.abort();
        }
    }

    /// DL-488 on `/ws`: a viewer attaching to a full-screen program that has
    /// printed more than the replay keeps is sent a cut replay, so the program
    /// is made to draw its whole screen again, at the size it has.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_ws_viewer_attaching_to_a_cut_full_screen_program_gets_a_repaint() {
        let _fresh = testing::fresh();
        const ID: u32 = 5161;
        let (channel, desktop) = desktop_channel();
        let pty = test_support::resize_listener(ID, test_support::Flood::AtStart, channel);
        wait_for("the program is past its replay", &desktop, b"ready-42", 1).await;
        let server = server().await;
        let (ws, _) = authed(&server).await;

        let viewer = Frames::attach(ws, ID).await;
        let redrawn = viewer
            .until(|v| contains(&v.output(), test_support::REDRAWN_AT_ITS_SIZE) > 0)
            .await;

        assert_eq!(
            (
                viewer.begins(),
                redrawn,
                crate::modules::pty::live_size(ID),
                pty.alive(),
            ),
            (
                vec![super::REPLAY_BEGIN_TRUNCATED],
                true,
                Some((80, 24)),
                true
            ),
            "viewer ends {:?}",
            String::from_utf8_lossy(&viewer.output()[viewer.output().len().saturating_sub(200)..]),
        );
    }

    /// DL-488 on a `/ws` resync: a viewer that fell behind a full-screen
    /// program is sent a fresh replay, cut like any other, so the program draws
    /// its whole screen again then too. The replay it attached to was whole,
    /// so nothing was redrawn before it fell behind.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_ws_viewer_resynced_to_a_cut_full_screen_program_gets_a_repaint() {
        let _fresh = testing::fresh();
        const ID: u32 = 5162;
        let (channel, desktop) = desktop_channel();
        let pty = test_support::resize_listener(ID, test_support::Flood::Never, channel);
        wait_for("the program is ready", &desktop, b"ready-42", 1).await;
        let server = server().await;
        let (ws, _) = authed(&server).await;

        let viewer = Frames::attach(ws, ID).await;
        let attached = viewer.until(|v| v.ended_replays() == 1).await;
        pty.outrun_viewers();
        let resynced = viewer
            .until(|v| v.begins().contains(&super::REPLAY_BEGIN_TRUNCATED))
            .await;
        let redrawn = viewer
            .until(|v| contains(&v.output(), test_support::REDRAWN_AT_ITS_SIZE) > 0)
            .await;

        assert_eq!(
            (
                attached,
                viewer.begins().first().copied(),
                resynced,
                redrawn,
                crate::modules::pty::live_size(ID),
                pty.alive(),
            ),
            (
                true,
                Some(super::REPLAY_BEGIN_COMPLETE),
                true,
                true,
                Some((80, 24)),
                true,
            ),
            "viewer ends {:?}",
            String::from_utf8_lossy(&viewer.output()[viewer.output().len().saturating_sub(200)..]),
        );
    }

    /// A repaint holds the terminal a row taller, and a key the viewer types
    /// meanwhile lands at once rather than after the hold. The viewer is still
    /// never told of the passing taller size.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_key_typed_while_a_repaint_holds_the_terminal_lands_without_waiting_for_it() {
        let _fresh = testing::fresh();
        const ID: u32 = 5163;
        let (channel, desktop) = desktop_channel();
        let pty = test_support::resize_listener(ID, test_support::Flood::AtStart, channel);
        wait_for("the program is past its replay", &desktop, b"ready-42", 1).await;
        // Far longer than `wait_for` waits, so a key held for the repaint
        // never lands in time. The wait limit may be no shorter than the hold.
        let server = server_with(&[
            ("HYLLA_REMOTE_TERMINAL__REPAINT_HOLD_MS", "60000"),
            ("HYLLA_REMOTE_TERMINAL__REPAINT_WAIT_LIMIT_MS", "60000"),
        ])
        .await;
        let (ws, _) = authed(&server).await;

        let viewer = Frames::attach(ws, ID).await;
        let replayed = viewer.until(|v| v.ended_replays() == 1).await;
        let deadline = Instant::now() + Duration::from_secs(10);
        while crate::modules::pty::live_size(ID) != Some((80, 25)) && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let holding = crate::modules::pty::live_size(ID);
        viewer.type_in(b"typed-in-the-hold\n");
        wait_for(
            "the key lands while the repaint holds",
            &desktop,
            b"typed-in-the-hold",
            1,
        )
        .await;

        assert_eq!(
            (
                replayed,
                holding,
                crate::modules::pty::live_size(ID),
                viewer.sizes(),
                pty.alive(),
            ),
            (
                true,
                Some((80, 25)),
                Some((80, 25)),
                vec![r#"{"cols":80,"rows":24}"#.to_owned()],
                true,
            ),
        );
    }

    /// The wait limit bounds the queue in time only. Without a count a viewer
    /// held off while pasting grows it without limit, and the honest answer is
    /// a named close rather than keystrokes quietly going missing.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_held_off_viewer_past_the_declared_queue_is_closed_by_name() {
        let _fresh = testing::fresh();
        const ID: u32 = 4949;
        let (pty, _desktop) = cat(ID);
        let server = server_with(&[
            ("HYLLA_REMOTE_TERMINAL__TYPING_HOLD_MS", "30000"),
            ("HYLLA_REMOTE_TERMINAL__TYPING_WAIT_LIMIT_MS", "60000"),
            ("HYLLA_REMOTE_TERMINAL__TYPING_QUEUE_MAX", "2"),
        ])
        .await;

        let (mut first, _) = authed(&server).await;
        attach(&mut first, ID).await.expect("the first attaches");
        let (mut second, _) = authed(&server).await;
        attach(&mut second, ID).await.expect("the second attaches");
        // The desktop's own keystroke holds every viewer off for 30 s, so the
        // second viewer's input can only pile up.
        super::share::typed_locally(ID).expect("the desktop types");

        // Two fill the declared queue; the third is the one with nowhere to go.
        for _ in 0..3 {
            second.send(&[0x00, b'x']).await;
        }
        let closed = next_binary(&mut second)
            .await
            .expect_err("the backlog closes it");

        assert_eq!(closed, (4007, "input_backlog".to_owned()));
        drop(first);
        drop(pty);
        super::share::release(ID, super::super::share::DESKTOP_CONNECTION);
    }
}
