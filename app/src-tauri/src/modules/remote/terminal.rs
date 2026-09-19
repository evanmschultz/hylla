//! The authenticated session surface (SESSIONS, ATTACH, output, input).

use super::auth::{CLOSE_REJECTED, REJECTED_REASON};
use super::link::{Incoming, LinkDown, SealedSocket};
use super::server::{Revocation, MAX_WRITE_BUFFER};
use super::share::{self, Holder, Live, SessionLimits};
use crate::modules::pty::fanout::{Delivery, Replay};
use crate::modules::pty::{remote_attach, remote_sessions};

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
const CLOSE_OPERATOR_BUSY: (u16, &str) = (4003, "operator_busy");
const CLOSE_UNKNOWN_SESSION: (u16, &str) = (4004, "unknown_session");
const CLOSE_SESSION_ENDED: (u16, &str) = (1001, "session_ended");
const CLOSE_UNSUPPORTED: (u16, &str) = (1003, "unsupported");

/// `/ws` carries no device label; the path itself is what a refused phone is
/// told holds the session.
const WS_DEVICE: &str = "a /ws viewer";

/// The only release path, so every way a connection ends frees the session.
struct TypistLease {
    id: u32,
    connection: u64,
}

impl TypistLease {
    fn take(id: u32) -> Result<Self, share::Held> {
        let connection = share::next_connection();
        let me = Holder {
            device: WS_DEVICE.to_owned(),
            connection,
        };
        share::claim(id, &me)?;
        Ok(Self { id, connection })
    }

    /// False once another connection took the session over.
    fn held(&self) -> bool {
        share::holds(self.id, self.connection)
    }
}

impl Drop for TypistLease {
    fn drop(&mut self) {
        share::release(self.id, self.connection);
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
    for chunk in bytes.chunks(MAX_WRITE_BUFFER - 1) {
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

const CLOSE_REVOKED: (u16, &str) = (CLOSE_REJECTED, REJECTED_REASON);

enum Next {
    Attach(u32),
    Refuse((u16, &'static str)),
    Closed,
    Gone,
}

async fn await_attach(socket: &mut SealedSocket, revocation: &mut Revocation) -> Next {
    let incoming = tokio::select! {
        () = revocation.revoked() => return Next::Refuse(CLOSE_REVOKED),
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
    let sessions = match serde_json::to_vec(&remote_sessions()) {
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
    let lease = match TypistLease::take(id) {
        Ok(lease) => lease,
        Err(held) => {
            log::debug!("remote: ATTACH refused: {held}");
            return socket.close(CLOSE_OPERATOR_BUSY).await;
        }
    };
    log::info!("remote: viewer attached to session id={id}");
    stream(socket, attach, &limits, &lease, &mut revocation).await;
    log::info!("remote: viewer detached from session id={id}");
}

async fn stream(
    mut socket: SealedSocket,
    attach: crate::modules::pty::RemoteAttach,
    limits: &SessionLimits,
    lease: &TypistLease,
    revocation: &mut Revocation,
) {
    let crate::modules::pty::RemoteAttach {
        owner: _,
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
    drop(replay);
    loop {
        tokio::select! {
            () = revocation.revoked() => return socket.close(CLOSE_REVOKED).await,
            delivery = subscriber.recv() => match delivery {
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
                    Ok(fresh) => sanitizer = fresh,
                    Err(LinkDown) => return,
                },
                None => return socket.close(CLOSE_SESSION_ENDED).await,
            },
            incoming = socket.recv() => match incoming {
                Incoming::Frame(frame) => match frame.split_first() {
                    Some((&TAG_INPUT, payload)) if !payload.is_empty() => {
                        // `/ws` has no read-only mode to fall back to: a phone
                        // whose session was taken over is told so and let go.
                        if !lease.held() {
                            return socket.close(CLOSE_OPERATOR_BUSY).await;
                        }
                        if let Err(e) = limits.write_input(&session, payload).await {
                            log::debug!("remote: input to session id={} failed: {e}", session.id());
                            return socket.close(CLOSE_SESSION_ENDED).await;
                        }
                    }
                    _ => return socket.close(CLOSE_UNSUPPORTED).await,
                },
                Incoming::Unsupported => return socket.close(CLOSE_UNSUPPORTED).await,
                // Detach only: the desktop session and its child are untouched.
                Incoming::Closed => return socket.finish().await,
                Incoming::Gone => return,
            },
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
                ("HYLLA_REMOTE_TERMINAL__CONCURRENT_CALLS", "8"),
                ("HYLLA_REMOTE_TERMINAL__PENDING_HANDSHAKES", "8"),
                ("HYLLA_REMOTE_TERMINAL__HANDSHAKES_PER_SOURCE", "64"),
                ("HYLLA_REMOTE_TERMINAL__HANDSHAKE_WINDOW_SECS", "60"),
                ("HYLLA_REMOTE_TERMINAL__RECORD_BUCKETS", "64,256,1024,65519"),
                ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_TICK_MS", "1"),
                ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_CHAFF_MIN_MS", "2"),
                ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_CHAFF_MAX_MS", "5"),
                ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_RECORD_BYTES", "256"),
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

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn declared_session_limits_govern_the_live_phone_path() {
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

    /// A DA1 query is answered and stripped by the production reader, so
    /// neither side ever sees it raw.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_phone_reads_what_the_production_pty_reader_filtered() {
        const ID: u32 = 4545;
        let (pty, desktop) = cat(ID);
        let server = server().await;
        let (mut ws, _) = authed(&server).await;
        attach(&mut ws, ID).await.expect("attached");
        let (_tx, phone, _reader) = collect_output(ws);

        test_support::desktop_write(ID, b"\x1b[c\nda-done\n").expect("desktop write");
        wait_for("desktop caught up", &desktop, b"da-done\r\n", 2).await;
        wait_for("phone caught up", &phone, b"da-done\r\n", 2).await;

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

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn second_remote_typist_is_refused_and_unknown_session_is_refused() {
        const ID: u32 = 4343;
        let (pty, _desktop) = cat(ID);
        let server = server().await;

        let (mut first, _) = authed(&server).await;
        attach(&mut first, ID).await.expect("first typist attaches");

        let (mut second, _) = authed(&server).await;
        let refused = attach(&mut second, ID).await;

        let (mut stranger, _) = authed(&server).await;
        let unknown = attach(&mut stranger, 999_999).await;

        tokio::time::timeout(Duration::from_secs(10), first.close())
            .await
            .expect("close handshake completes");
        let deadline = Instant::now() + Duration::from_secs(10);
        let readmitted = loop {
            let (mut third, _) = authed(&server).await;
            match attach(&mut third, ID).await {
                Ok(()) => break true,
                Err(_) if Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(20)).await
                }
                Err(_) => break false,
            }
        };

        assert_eq!(
            (refused, unknown, readmitted),
            (
                Err((4003, "operator_busy".to_owned())),
                Err((4004, "unknown_session".to_owned())),
                true
            )
        );
        drop(pty);
    }
}
