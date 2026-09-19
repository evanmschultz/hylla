//! The authenticated session surface (SESSIONS, ATTACH, output, input).

use axum::extract::ws::{CloseFrame, Message, WebSocket};
use tokio::sync::watch;

use super::auth::{CLOSE_REJECTED, REJECTED_REASON};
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

// Post-auth closes: the client has proven the token, so each refusal may say
// what it is, unlike the uniform pre-auth 4000.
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

pub(super) async fn close(socket: &mut WebSocket, (code, reason): (u16, &str)) {
    let frame = Message::Close(Some(CloseFrame {
        code,
        reason: reason.into(),
    }));
    // A peer that already hung up has nothing left to be told.
    let _ = socket.send(frame).await;
}

/// The close reply to a client's Close is only queued on read; flushing it
/// lets the client's closing handshake complete instead of hanging.
pub(super) async fn finish_close(mut socket: WebSocket) {
    // The peer asked to close; a failure here means it already has.
    let _ = futures_util::SinkExt::close(&mut socket).await;
}

fn tagged(tag: u8, payload: &[u8]) -> Message {
    let mut frame = Vec::with_capacity(1 + payload.len());
    frame.push(tag);
    frame.extend_from_slice(payload);
    Message::Binary(frame.into())
}

fn size_frame((cols, rows): (u16, u16)) -> Message {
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
    Gone,
}

/// Resolves once the secret this connection was admitted with is replaced or
/// its server is gone; a closed channel counts, so a dropped server never
/// leaves a session behind.
pub(super) async fn revoked(epoch: &mut watch::Receiver<u64>) {
    // Err means the sender is gone, which revokes just the same.
    let _ = epoch.changed().await;
}

async fn await_attach(socket: &mut WebSocket, epoch: &mut watch::Receiver<u64>) -> Next {
    loop {
        let frame = tokio::select! {
            () = revoked(epoch) => return Next::Refuse(CLOSE_REVOKED),
            frame = socket.recv() => frame,
        };
        match frame {
            Some(Ok(Message::Binary(frame))) => {
                return match parse_attach(&frame) {
                    Some(id) => Next::Attach(id),
                    None => Next::Refuse(CLOSE_UNKNOWN_SESSION),
                }
            }
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
            Some(Ok(Message::Text(_))) => return Next::Refuse(CLOSE_UNSUPPORTED),
            Some(Ok(Message::Close(_))) => {
                // The peer asked to close; a failure here means it already has.
                let _ = futures_util::SinkExt::close(socket).await;
                return Next::Gone;
            }
            Some(Err(_)) | None => return Next::Gone,
        }
    }
}

/// Replay-begin, the snapshot through a fresh sanitizer, Replay-end. The
/// returned sanitizer carries any string the snapshot left open into the live
/// stream that continues it.
async fn send_replay(
    socket: &mut WebSocket,
    replay: &Replay,
    limits: &SessionLimits,
) -> Result<Live, ()> {
    let clean = limits.replay(replay);
    let marker = if clean.truncated {
        REPLAY_BEGIN_TRUNCATED
    } else {
        REPLAY_BEGIN_COMPLETE
    };
    socket
        .send(tagged(TAG_REPLAY, &[marker]))
        .await
        .map_err(drop)?;
    if !clean.bytes.is_empty() {
        socket
            .send(tagged(TAG_OUTPUT, &clean.bytes))
            .await
            .map_err(drop)?;
    }
    socket
        .send(tagged(TAG_REPLAY, &[REPLAY_END]))
        .await
        .map_err(drop)?;
    Ok(clean.live)
}

/// `epoch` must have been subscribed while the admitting secret was current,
/// so a re-key between admission and here still ends the connection.
pub(super) async fn serve_authenticated(
    mut socket: WebSocket,
    limits: SessionLimits,
    mut epoch: watch::Receiver<u64>,
) {
    let sessions = match serde_json::to_vec(&remote_sessions()) {
        Ok(json) => json,
        Err(e) => {
            log::error!("remote: SESSIONS did not serialize: {e}");
            return;
        }
    };
    if socket.send(tagged(TAG_SESSIONS, &sessions)).await.is_err() {
        return;
    }
    let id = match await_attach(&mut socket, &mut epoch).await {
        Next::Attach(id) => id,
        Next::Refuse(code) => return close(&mut socket, code).await,
        Next::Gone => return,
    };
    let Some(attach) = remote_attach(id) else {
        log::debug!("remote: ATTACH to id={id} refused, not a shared live session");
        return close(&mut socket, CLOSE_UNKNOWN_SESSION).await;
    };
    let lease = match TypistLease::take(id) {
        Ok(lease) => lease,
        Err(held) => {
            log::debug!("remote: ATTACH refused: {held}");
            return close(&mut socket, CLOSE_OPERATOR_BUSY).await;
        }
    };
    log::info!("remote: viewer attached to session id={id}");
    stream(socket, attach, &limits, &lease, &mut epoch).await;
    log::info!("remote: viewer detached from session id={id}");
}

async fn stream(
    mut socket: WebSocket,
    attach: crate::modules::pty::RemoteAttach,
    limits: &SessionLimits,
    lease: &TypistLease,
    epoch: &mut watch::Receiver<u64>,
) {
    let crate::modules::pty::RemoteAttach {
        owner: _,
        session,
        mut size,
        replay,
        mut subscriber,
    } = attach;
    if socket.send(size_frame(size)).await.is_err() {
        return;
    }
    let Ok(mut sanitizer) = send_replay(&mut socket, &replay, limits).await else {
        return;
    };
    drop(replay);
    loop {
        tokio::select! {
            () = revoked(epoch) => return close(&mut socket, CLOSE_REVOKED).await,
            delivery = subscriber.recv() => match delivery {
                Some(Delivery::Output(chunk)) => {
                    // The desktop owns the size; a change shows up before the
                    // repaint output it caused, so the phone renders at it.
                    if let Some(now) = session.size() {
                        if now != size {
                            size = now;
                            if socket.send(size_frame(size)).await.is_err() {
                                return;
                            }
                        }
                    }
                    let clean = sanitizer.clean(&chunk);
                    if !clean.is_empty() && socket.send(tagged(TAG_OUTPUT, &clean)).await.is_err() {
                        return;
                    }
                }
                Some(Delivery::Resync(replay)) => match send_replay(&mut socket, &replay, limits).await {
                    Ok(fresh) => sanitizer = fresh,
                    Err(()) => return,
                },
                None => return close(&mut socket, CLOSE_SESSION_ENDED).await,
            },
            frame = socket.recv() => match frame {
                Some(Ok(Message::Binary(frame))) => match frame.split_first() {
                    Some((&TAG_INPUT, payload)) if !payload.is_empty() => {
                        // `/ws` has no read-only mode to fall back to: a phone
                        // whose session was taken over is told so and let go.
                        if !lease.held() {
                            return close(&mut socket, CLOSE_OPERATOR_BUSY).await;
                        }
                        if let Err(e) = limits.write_input(&session, payload).await {
                            log::debug!("remote: input to session id={} failed: {e}", session.id());
                            return close(&mut socket, CLOSE_SESSION_ENDED).await;
                        }
                    }
                    _ => return close(&mut socket, CLOSE_UNSUPPORTED).await,
                },
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                Some(Ok(Message::Text(_))) => return close(&mut socket, CLOSE_UNSUPPORTED).await,
                // Detach only: the desktop session and its child are untouched.
                Some(Ok(Message::Close(_))) => return finish_close(socket).await,
                Some(Err(_)) | None => return,
            },
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use futures_util::stream::SplitSink;
    use futures_util::{SinkExt, StreamExt};
    use hylla_config::{Cascade, Layer};
    use portable_pty::CommandBuilder;
    use tauri::ipc::{Channel, InvokeResponseBody, Response};
    use tokio::net::TcpStream;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use tokio_tungstenite::tungstenite::Message as WsMessage;
    use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

    use crate::modules::pty::test_support;
    use crate::modules::remote::{start_if_declared, RemoteAuth, RemoteServer};

    type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;
    type Bytes = Arc<Mutex<Vec<u8>>>;

    const ORIGIN: &str = "tauri://localhost";
    const SECRET: [u8; 32] = [7; 32];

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
            ]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned())),
        ));
        cascade.push(Layer::from_pairs(
            overrides
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
        ));
        start_if_declared(
            &cascade,
            RemoteAuth::from_bytes(SECRET),
            &crate::modules::remote::mock_app_handle(),
        )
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
        loop {
            match tokio::time::timeout(Duration::from_secs(10), ws.next()).await {
                Err(_) => panic!("no frame within 10 s"),
                Ok(Some(Ok(WsMessage::Binary(b)))) => return Ok(b.to_vec()),
                Ok(Some(Ok(WsMessage::Close(Some(f))))) => {
                    return Err((u16::from(f.code), f.reason.to_string()))
                }
                Ok(Some(Ok(WsMessage::Ping(_) | WsMessage::Pong(_)))) => continue,
                other => panic!("unexpected {other:?}"),
            }
        }
    }

    /// AUTH then SESSIONS; returns the socket and the SESSIONS JSON.
    async fn authed(server: &RemoteServer) -> (Ws, serde_json::Value) {
        let mut request = format!("ws://{}/ws", server.addr())
            .into_client_request()
            .expect("request");
        request
            .headers_mut()
            .insert("Origin", ORIGIN.parse().expect("origin"));
        let (mut ws, _) = tokio_tungstenite::connect_async(request)
            .await
            .expect("connect");
        let mut auth = vec![0x01, 0x01];
        auth.extend(SECRET.iter().flat_map(|b| format!("{b:02x}").into_bytes()));
        ws.send(WsMessage::Binary(auth.into())).await.expect("auth");
        let sessions = next_binary(&mut ws).await.expect("SESSIONS, not a close");
        assert_eq!(sessions[0], 0x03, "first post-auth frame is SESSIONS");
        let json = serde_json::from_slice(&sessions[1..]).expect("SESSIONS json");
        (ws, json)
    }

    async fn attach(ws: &mut Ws, id: u32) -> Result<(), (u16, String)> {
        let mut frame = vec![0x02];
        frame.extend(id.to_string().into_bytes());
        ws.send(WsMessage::Binary(frame.into()))
            .await
            .expect("attach");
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

    /// Collects every Output payload the viewer receives.
    fn collect_output(ws: Ws) -> (SplitSink<Ws, WsMessage>, Bytes, tokio::task::JoinHandle<()>) {
        let (tx, mut rx) = ws.split();
        let out: Bytes = Arc::default();
        let into = out.clone();
        let task = tokio::spawn(async move {
            while let Some(Ok(msg)) = rx.next().await {
                if let WsMessage::Binary(b) = msg {
                    if b.first() == Some(&0x00) {
                        into.lock().unwrap().extend_from_slice(&b[1..]);
                    }
                }
            }
        });
        (tx, out, task)
    }

    fn input(bytes: &[u8]) -> WsMessage {
        let mut frame = vec![0x00];
        frame.extend_from_slice(bytes);
        WsMessage::Binary(frame.into())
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

        tx.send(WsMessage::Close(None)).await.expect("close");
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

        tokio::time::timeout(Duration::from_secs(10), first.close(None))
            .await
            .expect("close handshake completes")
            .expect("first leaves");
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
