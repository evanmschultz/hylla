//! PTY commands over RPC. The phone never owns a terminal (DL-645 item 1): one
//! it starts is a desktop terminal from the moment it opens, and the phone
//! reaches it, as every terminal, by attaching. Its output arrives sanitized,
//! its input goes through the reply filter and the typing floor, and its size
//! is the screen of whichever side took it last. An attached phone always
//! says what fits its screen; the size moves only when that phone takes the
//! terminal.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

use serde::de::DeserializeOwned;
use serde_json::{json as value, Map, Value};
use tauri::ipc::{Channel, Response};
use tauri::{AppHandle, Manager, Runtime, State};

use super::super::share::{self, Holder, Live, SessionLimits};
use super::{channel, Args, Outbound, Reply, Table};
use crate::modules::pty::fanout::{Delivery, Replay};
use crate::modules::pty::{self as desktop, OpenRequest, PtyState, RemoteSession};
use crate::modules::workspace::WorkspaceRegistry;

/// The header the desktop UI names its PTY with on `pty_write`.
const PTY_ID_HEADER: &str = "x-pty-id";

/// One connection's view of a desktop PTY. A phone may attach the same PTY
/// more than once; `token` tells the views apart.
struct Attached {
    pty: u32,
    token: u64,
    /// This view's connection as a typist, under its device's lasting key.
    me: Holder,
    session: RemoteSession,
}

static ATTACHED: LazyLock<Mutex<Vec<Attached>>> = LazyLock::new(Mutex::default);
static NEXT_TOKEN: AtomicU64 = AtomicU64::new(0);

fn attached() -> MutexGuard<'static, Vec<Attached>> {
    ATTACHED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Each phone-opened terminal's opener, until that connection first attaches
/// it. The opener holds it from the open itself; its first attach is where
/// its screen first shows the terminal, so the hold runs again from there
/// (DL-657).
static OPENED_BY: LazyLock<Mutex<HashMap<u32, u64>>> = LazyLock::new(Mutex::default);

fn opened_by() -> MutexGuard<'static, HashMap<u32, u64>> {
    OPENED_BY.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Terminal `pty` ended: an opener that never attached it has nothing left
/// to hold first.
pub(crate) fn terminal_ended(pty: u32) {
    opened_by().remove(&pty);
}

/// Who opened `pty` and has not yet attached it.
#[cfg(test)]
pub(super) fn opener_of(pty: u32) -> Option<u64> {
    opened_by().get(&pty).copied()
}

/// No view and no opener waiting to attach, as a launch finds them.
/// `NEXT_TOKEN` stays: a token only tells one view from another.
#[cfg(test)]
pub(crate) fn reset() {
    attached().clear();
    opened_by().clear();
}

/// Names each of these statics a launch would not find as it is now.
#[cfg(test)]
pub(crate) fn touched(found: &mut Vec<&'static str>) {
    if !attached().is_empty() {
        found.push("rpc::pty::ATTACHED");
    }
    if !opened_by().is_empty() {
        found.push("rpc::pty::OPENED_BY");
    }
}

/// A view of `pty` on `connection`, which that connection also opened, with
/// no terminal behind it: the state a live attach leaves, with no shell.
#[cfg(test)]
pub(crate) fn viewed_without_a_shell(pty: u32, connection: u64) {
    attached().push(Attached {
        pty,
        token: NEXT_TOKEN.fetch_add(1, Ordering::Relaxed),
        me: Holder::of_connection("a phone".to_owned(), connection, None),
        session: RemoteSession::closed(pty),
    });
    opened_by().insert(pty, connection);
}

/// True once, for the connection that opened `pty`, on its first attach.
fn first_view_of_opener(pty: u32, connection: u64) -> bool {
    let mut opened = opened_by();
    let mine = opened.get(&pty) == Some(&connection);
    if mine {
        opened.remove(&pty);
    }
    mine
}

/// This connection as the typist of `pty`, if it attached it.
fn viewer_of(pty: u32, out: &Outbound) -> Option<(Holder, RemoteSession)> {
    attached()
        .iter()
        .find(|a| a.pty == pty && a.me.connection == out.connection)
        .map(|a| (a.me.clone(), a.session.clone()))
}

/// A view ended; the typing floor clears only with this connection's last view.
fn detach(pty: u32, connection: u64, token: u64) {
    let mut all = attached();
    all.retain(|a| a.token != token);
    let still = all
        .iter()
        .any(|a| a.pty == pty && a.me.connection == connection);
    drop(all);
    if !still {
        share::release(pty, connection);
    }
}

pub(super) fn register<R: Runtime>(table: &mut Table, app: &AppHandle<R>, limits: SessionLimits) {
    table.add("pty_list_shells", |_, _| async {
        serde_json::to_value(desktop::pty_list_shells())
            .map(Reply::Json)
            .map_err(|e| e.to_string())
    });

    let held = app.clone();
    let opening = limits.clone();
    table.add("pty_open", move |args, out| {
        let app = held.clone();
        let hold = opening.typing_hold();
        async move { open(app, args, &out, hold).await }
    });

    // `readAgain`: a phone's Try again on a tab the desktop could not read.
    // The windows read their shells again, as their own Try again does, and
    // the list that read changes reaches every phone as any change does.
    let held = app.clone();
    table.add("remote_sessions", move |args, _| {
        let app = held.clone();
        async move {
            const CMD: &str = "remote_sessions";
            // A listing takes no other argument, and a bytes body asks nothing.
            let read_again: Option<bool> = match &args {
                Args::Json(map) => arg(CMD, map, "readAgain")?,
                Args::Raw { .. } => None,
            };
            if read_again == Some(true) {
                use tauri::Emitter;
                app.emit(desktop::READ_AGAIN_EVENT, ())
                    .map_err(|e| format!("{CMD}: asking the windows to read again: {e}"))?;
            }
            Ok(Reply::Json(desktop::phone_sessions()))
        }
    });

    // The same list, names and closing the desktop's own Settings and MCP
    // have: every terminal is the desktop's, and each surface may see, name
    // and end any of them.
    table.add("pty_sessions", |_, _| async {
        blocking(|| {
            serde_json::to_value(desktop::terminal_sessions()?)
                .map(Reply::Json)
                .map_err(|e| e.to_string())
        })
        .await
    });

    let held = app.clone();
    table.add("pty_rename", move |args, _| {
        let app = held.clone();
        async move {
            const CMD: &str = "pty_rename";
            let args = json(CMD, args)?;
            let id: u32 = arg(CMD, &args, "id")?;
            let name: Option<String> = arg(CMD, &args, "name")?;
            blocking(move || {
                desktop::rename(&app, id, name)?;
                Ok(Reply::Json(Value::Null))
            })
            .await
        }
    });

    table.add("pty_end", |args, _| async move {
        const CMD: &str = "pty_end";
        let args = json(CMD, args)?;
        let id: u32 = arg(CMD, &args, "id")?;
        blocking(move || {
            desktop::remote_end(id)?;
            Ok(Reply::Json(Value::Null))
        })
        .await
    });

    table.add("pty_reset_modes", |args, _| async move {
        const CMD: &str = "pty_reset_modes";
        let args = json(CMD, args)?;
        let id: u32 = arg(CMD, &args, "id")?;
        blocking(move || {
            desktop::reset_modes(id)?;
            Ok(Reply::Json(Value::Null))
        })
        .await
    });

    let held = limits.clone();
    table.add("remote_pty_attach", move |args, out| {
        let answer = attach(&held, args, out);
        async move { answer }
    });

    table.add("terminal_owner", |args, _| {
        let answer = json("terminal_owner", args)
            .and_then(|args| arg::<u32>("terminal_owner", &args, "id"))
            .and_then(|id| {
                serde_json::to_value(share::owner_of(id))
                    .map(Reply::Json)
                    .map_err(|e| e.to_string())
            });
        async move { answer }
    });

    // A tap is the phone saying what a keystroke says, so it takes the session
    // the same way one does: refused only while the other side is mid-burst,
    // and the refusal names the wait so the tap can be sent again.
    let held = limits.clone();
    table.add("terminal_take", move |args, out| {
        let answer = json("terminal_take", args)
            .and_then(|args| arg::<u32>("terminal_take", &args, "id"))
            .and_then(|id| {
                let (me, _) = viewer_of(id, &out).ok_or_else(|| {
                    format!("terminal_take: pty {id} is not attached by this connection")
                })?;
                share::claim(id, &me, held.typing_hold()).map_err(|held| held.to_string())?;
                log::info!(
                    "remote: {} (connection {}) took control of terminal {id}",
                    me.device,
                    me.connection
                );
                // The answer is the owner itself: a phone whose owner event is
                // lost still learns it holds the terminal it just took.
                serde_json::to_value(share::owner_of(id))
                    .map(Reply::Json)
                    .map_err(|e| e.to_string())
            });
        async move { answer }
    });

    table.add("pty_write", move |args, out| {
        let limits = limits.clone();
        async move {
            let (id, bytes) = raw_write(args)?;
            let (me, session) =
                viewer_of(id, &out).ok_or_else(|| desktop::unattached("pty_write", id))?;
            // Refused only while the other side is mid-burst, and the refusal
            // names the wait so the caller resends itself.
            if share::is_interaction(&bytes) {
                share::claim(id, &me, limits.typing_hold()).map_err(|held| held.to_string())?;
            }
            limits
                .write_input(&session, &bytes)
                .await
                .map_err(|e| format!("pty_write: pty {id}: {e}"))?;
            Ok(Reply::Json(Value::Null))
        }
    });

    table.add("pty_resize", move |args, out| {
        let answer = json("pty_resize", args).and_then(|args| {
            let id = arg("pty_resize", &args, "id")?;
            let cols = cells("pty_resize", &args, "cols")?;
            let rows = cells("pty_resize", &args, "rows")?;
            let (me, _) =
                viewer_of(id, &out).ok_or_else(|| desktop::unattached("pty_resize", id))?;
            share::phone_size(id, &me, cols, rows);
            Ok(Reply::Json(Value::Null))
        });
        async move { answer }
    });

    let held = app.clone();
    table.add("pty_close", move |args, _| {
        let app = held.clone();
        async move {
            let args = json("pty_close", args)?;
            let id = arg("pty_close", &args, "id")?;
            let state = managed::<PtyState, _>(&app)?;
            opened_by().remove(&id);
            desktop::remote_close(&app, &state, id)?;
            Ok(Reply::Json(Value::Null))
        }
    });
}

/// Starts a terminal on the desktop for the phone: a desktop terminal like any
/// other, which every desktop window is told of and the phone then attaches.
/// The answer names its shell, so the phone attaches to that shell and no
/// other. The phone that asked holds it first, from before any window or list
/// can see it (DL-657 item 2, DL-686 item 1), so its `device` is required.
async fn open<R: Runtime>(
    app: AppHandle<R>,
    args: Args,
    out: &Outbound,
    hold: std::time::Duration,
) -> Result<Reply, String> {
    const CMD: &str = "pty_open";
    let args = json(CMD, args)?;
    let connection = out.connection;
    let me = Holder::of_connection(device_arg(CMD, &args)?, connection, out.device.as_deref());
    let hold_first: desktop::HoldFirst = Box::new(move |id| {
        opened_by().insert(id, connection);
        // Nothing can hold a terminal nobody has seen yet; a refusal here is
        // a fault, said rather than dropped.
        if let Err(held) = share::claim_opened(id, &me, hold) {
            log::error!("remote rpc: opener of pty {id} not given control: {held}");
        }
    });
    let request = OpenRequest {
        cols: arg(CMD, &args, "cols")?,
        rows: arg(CMD, &args, "rows")?,
        cwd: arg(CMD, &args, "cwd")?,
        workspace: arg(CMD, &args, "workspace")?,
        blocks: arg(CMD, &args, "blocks")?,
        shell: arg(CMD, &args, "shell")?,
        // Required, as the desktop's own `pty_open` requires it: what the
        // desktop tab that binds it replays.
        replay_ring_bytes: Some(arg(CMD, &args, "replayRingBytes")?),
        page: None,
        replaces: arg(CMD, &args, "replaces")?,
        hold_first: Some(hold_first),
    };
    let state = managed::<PtyState, _>(&app)?;
    let registry = managed::<WorkspaceRegistry, _>(&app)?;
    let opened = desktop::open(app.clone(), &state, &registry, request).await?;
    serde_json::to_value(opened)
        .map(Reply::Json)
        .map_err(|e| e.to_string())
}

/// One side of a grid. Zero is not a size: a pty at zero columns or zero rows
/// has nowhere to put a character, and the terminal it sizes would be kept
/// there until someone typed again.
fn cells(cmd: &str, args: &Map<String, Value>, key: &str) -> Result<u16, String> {
    match arg::<u16>(cmd, args, key)? {
        0 => Err(invalid(cmd, key, "must be at least 1 cell")),
        n => Ok(n),
    }
}

/// Shown to whoever is refused while this device types, so it must name one.
fn device_arg(cmd: &str, args: &Map<String, Value>) -> Result<String, String> {
    let device: String = arg(cmd, args, "device")?;
    if device.trim().is_empty() || device.chars().any(char::is_control) {
        return Err(invalid(
            cmd,
            "device",
            format!("{device:?} names no device: it must be non-blank with no control characters"),
        ));
    }
    Ok(device)
}

/// Answers the desktop's size and the declared limit on resending held-off
/// keystrokes; `onData` then streams the size, replay-begin, the sanitized
/// replay, replay-end and live output. The limit travels here because the
/// phone must never compile one in, and attach is the first thing it learns
/// before it can type. Attaching claims no right to type — control follows
/// whoever actually types — except for the phone that opened the terminal,
/// which already holds it and holds it again from its first view.
fn attach(limits: &SessionLimits, args: Args, out: Outbound) -> Result<Reply, String> {
    const CMD: &str = "remote_pty_attach";
    let args = json(CMD, args)?;
    let id: u32 = arg(CMD, &args, "id")?;
    let device = device_arg(CMD, &args)?;
    let on_data: Channel<Response> = channel_arg(CMD, &args, "onData", &out)?;
    let view = desktop::remote_attach(id)
        .ok_or_else(|| format!("{CMD}: pty {id} is not a shared live desktop session"))?;
    let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
    let connection = out.connection;
    let me = Holder::of_connection(device, connection, out.device.as_deref());
    attached().push(Attached {
        pty: id,
        token,
        me: me.clone(),
        session: view.session.clone(),
    });
    if first_view_of_opener(id, connection) {
        // The opener holds it without typing (DL-657 item 2): no end is told
        // it types. Refused only while another side holds it, by typing or by
        // having just opened it; that side keeps it, as against a keystroke.
        if let Err(held) = share::claim_opened(id, &me, limits.typing_hold()) {
            log::info!("remote rpc: opener of pty {id} not given control: {held}");
        }
    } else {
        share::rebind(id, &me);
    }
    let (cols, rows) = view.size;
    log::info!("remote rpc: attached session id={id} at {cols}x{rows}");
    let wait_limit_ms = limits.typing_wait_limit().as_millis() as u64;
    let limits = limits.clone();
    tokio::spawn(async move {
        if let Err(e) = stream(on_data, view, &limits, &out).await {
            log::warn!("remote rpc: attached pty {id} stopped streaming: {e}");
        }
        detach(id, connection, token);
    });
    Ok(Reply::Json(value!({
        "cols": cols,
        "rows": rows,
        "typingWaitLimitMs": wait_limit_ms,
        // The same number a refusal names and the ownership cursor carries:
        // without it this phone cannot tell its own hold from the other end's.
        "connection": connection,
    })))
}

fn send_json(on_data: &Channel<Response>, message: &Value) -> tauri::Result<()> {
    on_data.send(Response::new(message.to_string()))
}

/// A channel JSON frame's tag, channel and index.
const CH_JSON_HEAD: usize = 1 + 4 + 4;
/// `{"replay":"sizes","sizes":[]}`, around the entries.
const SIZES_ENVELOPE: usize = 29;
/// The longest one size can be: `[18446744073709551615,65535,65535],`.
const SIZE_ENTRY_MAX: usize = 35;

/// How many sizes one message carries and still fits a `max_frame` frame.
fn sizes_per_message(max_frame: usize) -> usize {
    (max_frame.saturating_sub(CH_JSON_HEAD + SIZES_ENVELOPE) / SIZE_ENTRY_MAX).max(1)
}

/// Begin, then the sizes the replay was drawn at, then its bytes, then end.
/// The sizes go in as many messages as the frame bound needs, never cut: a
/// size left out would have the phone read its part at the wrong width.
fn send_replay(
    on_data: &Channel<Response>,
    limits: &SessionLimits,
    replay: &Replay,
    max_frame: usize,
) -> tauri::Result<Live> {
    let clean = limits.replay(replay);
    send_json(
        on_data,
        &value!({"replay": "begin", "truncated": clean.truncated}),
    )?;
    for part in clean.sizes.chunks(sizes_per_message(max_frame)) {
        let sizes: Vec<_> = part.iter().map(|s| (s.at, s.cols, s.rows)).collect();
        send_json(on_data, &value!({"replay": "sizes", "sizes": sizes}))?;
    }
    if !clean.bytes.is_empty() {
        on_data.send(Response::new(clean.bytes))?;
    }
    send_json(on_data, &value!({"replay": "end"}))?;
    Ok(clean.live)
}

/// Ends when the session does or the connection does; dropping `on_data`
/// then tells the phone its channel is over.
async fn stream(
    on_data: Channel<Response>,
    view: desktop::RemoteAttach,
    limits: &SessionLimits,
    out: &Outbound,
) -> tauri::Result<()> {
    let desktop::RemoteAttach {
        session,
        mut size,
        replay,
        mut subscriber,
        ..
    } = view;
    let size_of = |(cols, rows): (u16, u16)| value!({"size": {"cols": cols, "rows": rows}});
    send_json(&on_data, &size_of(size))?;
    let mut live = send_replay(&on_data, limits, &replay, out.max_frame)?;
    limits.repaint_after(&session, &replay).await;
    drop(replay);
    loop {
        let delivery = tokio::select! {
            () = out.frames.closed() => return Ok(()),
            delivery = subscriber.recv() => delivery,
        };
        match delivery {
            Some(Delivery::Output(chunk)) => {
                // Whoever took the terminal sets its size; a change precedes
                // the repaint it caused, so the phone renders that repaint at it.
                if let Some(now) = session.size().filter(|now| *now != size) {
                    size = now;
                    send_json(&on_data, &size_of(size))?;
                }
                let clean = live.clean(&chunk);
                if !clean.is_empty() {
                    on_data.send(Response::new(clean))?;
                }
            }
            Some(Delivery::Resync(replay)) => {
                live = send_replay(&on_data, limits, &replay, out.max_frame)?;
                limits.repaint_after(&session, &replay).await;
            }
            None => return Ok(()),
        }
    }
}

/// `pty_write`'s id travels as a header beside the raw keystrokes, as the
/// desktop UI invokes it.
fn raw_write(args: Args) -> Result<(u32, Vec<u8>), String> {
    let Args::Raw { headers, body } = args else {
        return Err("pty_write: expected raw body".to_owned());
    };
    let id = written_pty(&headers)
        .ok_or_else(|| format!("pty_write: missing {PTY_ID_HEADER} header"))?;
    Ok((id, body))
}

/// The PTY a `pty_write` names.
pub(super) fn written_pty(headers: &[(String, String)]) -> Option<u32> {
    headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(PTY_ID_HEADER))
        .and_then(|(_, value)| value.parse().ok())
}

fn json(cmd: &str, args: Args) -> Result<Map<String, Value>, String> {
    match args {
        Args::Json(map) => Ok(map),
        Args::Raw { .. } => Err(format!(
            "command {cmd} expected JSON arguments but the IPC call used a bytes payload"
        )),
    }
}

fn invalid(cmd: &str, key: &str, e: impl std::fmt::Display) -> String {
    format!("invalid args `{key}` for command `{cmd}`: {e}")
}

/// Read as Tauri reads a command argument: an absent key is `null`, which only
/// an optional parameter accepts.
fn arg<T: DeserializeOwned>(cmd: &str, args: &Map<String, Value>, key: &str) -> Result<T, String> {
    match args.get(key) {
        Some(value) => T::deserialize(value).map_err(|e| invalid(cmd, key, e)),
        None => T::deserialize(&Value::Null).map_err(|_| {
            invalid(
                cmd,
                key,
                format!("command {cmd} missing required key {key}"),
            )
        }),
    }
}

fn channel_arg<T>(
    cmd: &str,
    args: &Map<String, Value>,
    key: &str,
    out: &Outbound,
) -> Result<tauri::ipc::Channel<T>, String> {
    let value = args.get(key).unwrap_or(&Value::Null);
    channel::remote(value, out).map_err(|e| invalid(cmd, key, e))
}

/// Tauri panics on unmanaged state; a remote call answers ERR instead.
fn managed<T: Send + Sync + 'static, R: Runtime>(
    app: &AppHandle<R>,
) -> Result<State<'_, T>, String> {
    app.try_state::<T>().ok_or_else(|| {
        format!(
            "desktop state {} is not managed",
            std::any::type_name::<T>()
        )
    })
}

/// The PTY writer and master are std Mutexes over file descriptors; keep them
/// off the runtime that serves the socket.
async fn blocking<F>(work: F) -> Result<Reply, String>
where
    F: FnOnce() -> Result<Reply, String> + Send + 'static,
{
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_sessions::ring::SizeAt;
    use tauri::ipc::InvokeResponseBody;

    use super::super::frames::DesktopFrame;
    use super::super::tests::{max_frame, session_limits};
    use super::*;

    #[derive(Debug, PartialEq)]
    enum Sent {
        Json(Value),
        Raw(Vec<u8>),
    }

    /// Everything one attach's replay sends the phone, in order.
    fn replay_sent(replay: &Replay, max_frame: usize) -> Vec<Sent> {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let into = sent.clone();
        let on_data = Channel::new(move |body| {
            let message = match body {
                InvokeResponseBody::Json(json) => Sent::Json(serde_json::from_str(&json)?),
                InvokeResponseBody::Raw(bytes) => Sent::Raw(bytes),
            };
            into.lock().unwrap().push(message);
            Ok(())
        });
        send_replay(&on_data, &session_limits(), replay, max_frame).expect("the replay is sent");
        drop(on_data);
        Arc::try_unwrap(sent).unwrap().into_inner().unwrap()
    }

    fn size(at: u64, cols: u16, rows: u16) -> SizeAt {
        SizeAt { at, cols, rows }
    }

    /// A phone reading a replay at one width loses the first row of a line
    /// a shell wrapped at another, so the attach says where each size began,
    /// counted in the bytes the phone gets: what the filter took out before a
    /// change of size moves that change earlier.
    #[test]
    fn a_phone_attach_carries_the_size_each_part_was_drawn_at() {
        let _fresh = crate::modules::remote::testing::fresh();
        let wide = b"0123456789";
        let clipboard = b"\x1b]52;c;aGk=\x07";
        let narrow = b"abcdefghij";
        let replay = Replay {
            bytes: [&wide[..], clipboard, narrow].concat(),
            truncated: false,
            sizes: vec![
                size(0, 100, 30),
                size((wide.len() + clipboard.len()) as u64, 40, 30),
            ],
        };
        assert_eq!(
            replay_sent(&replay, max_frame()),
            [
                Sent::Json(value!({"replay": "begin", "truncated": false})),
                Sent::Json(value!({"replay": "sizes", "sizes": [[0, 100, 30], [10, 40, 30]]})),
                Sent::Raw([&wide[..], narrow].concat()),
                Sent::Json(value!({"replay": "end"})),
            ],
        );
    }

    /// The sizes a phone is sent, in order, and the size of the largest
    /// message carrying them once framed, which must fit `max_frame`.
    fn sizes_framed(sent: &[Sent], max_frame: usize) -> (Vec<SizeAt>, usize, usize) {
        let mut sizes = Vec::new();
        let (mut messages, mut largest) = (0, 0);
        for (index, message) in sent.iter().enumerate() {
            let Sent::Json(payload) = message else {
                continue;
            };
            let framed = DesktopFrame::ChJson {
                channel: 1,
                index: index as u32,
                payload: payload.clone(),
            }
            .encode_within(max_frame)
            .unwrap_or_else(|e| panic!("a replay message outgrew the {max_frame} B frame: {e}"));
            largest = largest.max(framed.len());
            if payload["replay"] != "sizes" {
                continue;
            }
            messages += 1;
            let carried: Vec<(u64, u16, u16)> =
                serde_json::from_value(payload["sizes"].clone()).expect("sizes as triples");
            sizes.extend(
                carried
                    .into_iter()
                    .map(|(at, cols, rows)| size(at, cols, rows)),
            );
        }
        (sizes, messages, largest)
    }

    #[test]
    fn huge_source_offsets_are_rebased_before_a_truncated_replay_is_sent() {
        let _fresh = crate::modules::remote::testing::fresh();
        use crate::modules::pty::fanout::{Fanout, FanoutLimits};

        let mut sizes: Vec<_> = (0..512)
            .map(|i| size(i * 8, 60 + (i % 140) as u16, 24))
            .collect();
        sizes.extend(
            [(1_u64 << 53) - 1, 1_u64 << 53, (1_u64 << 53) + 1, u64::MAX]
                .into_iter()
                .enumerate()
                .map(|(i, at)| size(at, 100 + i as u16, 24)),
        );
        let source = Replay {
            bytes: b"output!\n".repeat(512),
            truncated: true,
            sizes,
        };
        let fanout = Fanout::new(FanoutLimits {
            ring_bytes: 2048,
            broadcast_chunks: 1,
        });
        fanout.seed(&source.bytes, source.truncated, &source.sizes);
        let (seeded, _subscriber) = fanout.attach();
        assert!(seeded.truncated);
        assert!(seeded.sizes.len() > 200);
        for replay in [&source, &seeded] {
            let expected: Vec<_> = replay
                .sizes
                .iter()
                .map(|s| size(s.at.min(replay.bytes.len() as u64), s.cols, s.rows))
                .collect();
            for bound in [max_frame(), 1024] {
                let sent = replay_sent(replay, bound);
                let (got, messages, _) = sizes_framed(&sent, bound);
                let bytes: Vec<u8> = sent
                    .iter()
                    .filter_map(|s| match s {
                        Sent::Raw(bytes) => Some(bytes.as_slice()),
                        _ => None,
                    })
                    .flatten()
                    .copied()
                    .collect();
                assert_eq!(bytes, replay.bytes);
                assert_eq!(got, expected);
                assert!(got.iter().all(|s| s.at <= bytes.len() as u64));
                assert!(got.iter().all(|s| s.at < (1_u64 << 53)));
                assert!(got.windows(2).all(|s| s[0].at <= s[1].at));
                if bound == 1024 {
                    assert!(messages > 1);
                }
            }
        }
    }

    /// A window dragged for a while leaves a size every few lines of a large
    /// ring. Every size reaches the phone, and no message outgrows the frame
    /// bound: at the shipped bound, and at one so tight the sizes need many
    /// messages (DL-628).
    #[test]
    fn a_phone_replay_carries_every_size_within_the_frame_bound() {
        let _fresh = crate::modules::remote::testing::fresh();
        const RING: usize = 1 << 20;
        const EVERY: usize = 128;
        let line = b"a long line of output that a shell wraps at the width it has\r\n";
        let bytes: Vec<u8> = line.iter().copied().cycle().take(RING).collect();
        let sizes: Vec<SizeAt> = (0..RING / EVERY)
            .map(|i| {
                size(
                    (i * EVERY) as u64,
                    60 + (i % 140) as u16,
                    20 + (i % 40) as u16,
                )
            })
            .collect();
        let replay = Replay {
            bytes,
            truncated: true,
            sizes: sizes.clone(),
        };
        let shipped = max_frame();
        let tight = 1024;
        let (at_shipped, shipped_messages, shipped_largest) =
            sizes_framed(&replay_sent(&replay, shipped), shipped);
        let (at_tight, tight_messages, tight_largest) =
            sizes_framed(&replay_sent(&replay, tight), tight);
        println!(
            "{} sizes over a {RING} B replay: {shipped_messages} message(s), largest {shipped_largest} B of {shipped} B; \
             at a {tight} B frame {tight_messages} messages, largest {tight_largest} B",
            sizes.len()
        );
        assert_eq!(
            (
                at_shipped == sizes,
                shipped_messages,
                at_tight == sizes,
                tight_messages > 1
            ),
            (true, 1, true, true),
        );
    }
}
