//! PTY commands over RPC. A PTY the phone opens is marked as the phone's, and
//! only such a PTY takes its input, size and close from here, and gives its
//! output back to that phone on a new link. A desktop PTY is
//! reached by attaching: its output arrives sanitized, its input goes through
//! the reply filter and the typing floor, and its size is the screen of
//! whichever side took it last. An attached phone always says what fits its
//! screen; the size moves only when that phone takes the terminal.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

use serde::de::DeserializeOwned;
use serde_json::{json as value, Map, Value};
use tauri::ipc::{Channel, Response};
use tauri::{AppHandle, Manager, Runtime, State};

use super::super::share::{self, Holder, Live, SessionLimits};
use super::{channel, Args, Outbound, Reply, Table};
use crate::modules::pty::fanout::{Delivery, Replay};
use crate::modules::pty::{self as desktop, OpenRequest, Owner, PtyState, RemoteSession};
use crate::modules::workspace::WorkspaceRegistry;

/// The header the desktop UI names its PTY with on `pty_write`.
const PTY_ID_HEADER: &str = "x-pty-id";

/// One connection's view of a desktop PTY. A phone may attach the same PTY
/// more than once; `token` tells the views apart.
struct Attached {
    pty: u32,
    connection: u64,
    token: u64,
    device: String,
    session: RemoteSession,
}

static ATTACHED: LazyLock<Mutex<Vec<Attached>>> = LazyLock::new(Mutex::default);
static NEXT_TOKEN: AtomicU64 = AtomicU64::new(0);

fn attached() -> MutexGuard<'static, Vec<Attached>> {
    ATTACHED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// This connection as the typist of `pty`, if it attached it.
fn viewer_of(pty: u32, out: &Outbound) -> Option<(Holder, RemoteSession)> {
    attached()
        .iter()
        .find(|a| a.pty == pty && a.connection == out.connection)
        .map(|a| {
            (
                Holder {
                    device: a.device.clone(),
                    connection: a.connection,
                },
                a.session.clone(),
            )
        })
}

/// A view ended; the typing floor clears only with this connection's last view.
fn detach(pty: u32, connection: u64, token: u64) {
    let mut all = attached();
    all.retain(|a| a.token != token);
    let still = all
        .iter()
        .any(|a| a.pty == pty && a.connection == connection);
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
    table.add("pty_open", move |args, out| {
        let app = held.clone();
        async move { open(app, args, &out).await }
    });

    table.add("remote_sessions", |_, _| async {
        serde_json::to_value(desktop::desktop_sessions())
            .map(Reply::Json)
            .map_err(|e| e.to_string())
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

    // Another phone's own terminal is refused to each of these, by the one
    // rule `pty_close` keeps too.
    let held = app.clone();
    table.add("pty_rename", move |args, out| {
        let app = held.clone();
        async move {
            const CMD: &str = "pty_rename";
            let args = json(CMD, args)?;
            let id: u32 = arg(CMD, &args, "id")?;
            let name: Option<String> = arg(CMD, &args, "name")?;
            let phone = out.phone;
            blocking(move || {
                desktop::rename(&app, id, name, Some(phone))?;
                Ok(Reply::Json(Value::Null))
            })
            .await
        }
    });

    table.add("pty_end", |args, out| async move {
        const CMD: &str = "pty_end";
        let args = json(CMD, args)?;
        let id: u32 = arg(CMD, &args, "id")?;
        let phone = out.phone;
        blocking(move || {
            desktop::remote_end(id, phone)?;
            Ok(Reply::Json(Value::Null))
        })
        .await
    });

    table.add("pty_reset_modes", |args, out| async move {
        const CMD: &str = "pty_reset_modes";
        let args = json(CMD, args)?;
        let id: u32 = arg(CMD, &args, "id")?;
        let phone = out.phone;
        blocking(move || {
            desktop::reset_modes(id, Some(phone))?;
            Ok(Reply::Json(Value::Null))
        })
        .await
    });

    // A phone's own terminal is bound to channels on one link; when that link
    // drops they die with it, and this binds the terminal to the new link's.
    let held = app.clone();
    table.add("remote_pty_reattach", move |args, out| {
        let app = held.clone();
        async move {
            const CMD: &str = "remote_pty_reattach";
            let args = json(CMD, args)?;
            let id = arg(CMD, &args, "id")?;
            let on_data = channel_arg(CMD, &args, "onData", &out)?;
            let on_exit = channel_arg(CMD, &args, "onExit", &out)?;
            let phone = out.phone;
            blocking(move || {
                let state = managed::<PtyState, _>(&app)?;
                let got = desktop::remote_reattach(&state, id, phone, on_data, on_exit)?;
                serde_json::to_value(got)
                    .map(Reply::Json)
                    .map_err(|e| e.to_string())
            })
            .await
        }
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

    let held = app.clone();
    table.add("pty_write", move |args, out| {
        let (app, limits) = (held.clone(), limits.clone());
        async move {
            let (id, bytes) = raw_write(args)?;
            if let Some((me, session)) = viewer_of(id, &out) {
                // Refused only while the other side is mid-burst, and the
                // refusal names the wait so the caller resends itself.
                if share::is_interaction(&bytes) {
                    share::claim(id, &me, limits.typing_hold()).map_err(|held| held.to_string())?;
                }
                limits
                    .write_input(&session, &bytes)
                    .await
                    .map_err(|e| format!("pty_write: pty {id}: {e}"))?;
                return Ok(Reply::Json(Value::Null));
            }
            let phone = out.phone;
            blocking(move || {
                let state = managed::<PtyState, _>(&app)?;
                desktop::remote_write(&state, id, &bytes, phone)?;
                Ok(Reply::Json(Value::Null))
            })
            .await
        }
    });

    let held = app.clone();
    table.add("pty_resize", move |args, out| {
        let app = held.clone();
        async move {
            let args = json("pty_resize", args)?;
            let id = arg("pty_resize", &args, "id")?;
            let cols = cells("pty_resize", &args, "cols")?;
            let rows = cells("pty_resize", &args, "rows")?;
            if let Some((me, _)) = viewer_of(id, &out) {
                share::phone_size(id, &me, cols, rows);
                return Ok(Reply::Json(Value::Null));
            }
            let phone = out.phone;
            blocking(move || {
                let state = managed::<PtyState, _>(&app)?;
                desktop::remote_resize(&state, id, cols, rows, phone)?;
                Ok(Reply::Json(Value::Null))
            })
            .await
        }
    });

    let held = app.clone();
    table.add("pty_close", move |args, out| {
        let app = held.clone();
        async move {
            let args = json("pty_close", args)?;
            let id = arg("pty_close", &args, "id")?;
            let state = managed::<PtyState, _>(&app)?;
            desktop::remote_close(&state, id, out.phone)?;
            Ok(Reply::Json(Value::Null))
        }
    });
}

async fn open<R: Runtime>(app: AppHandle<R>, args: Args, out: &Outbound) -> Result<Reply, String> {
    const CMD: &str = "pty_open";
    let args = json(CMD, args)?;
    // Tauri's camelCase rename of `on_data`/`on_exit`, as the desktop UI sends them.
    let request = OpenRequest {
        cols: arg(CMD, &args, "cols")?,
        rows: arg(CMD, &args, "rows")?,
        cwd: arg(CMD, &args, "cwd")?,
        workspace: arg(CMD, &args, "workspace")?,
        blocks: arg(CMD, &args, "blocks")?,
        shell: arg(CMD, &args, "shell")?,
        // Required, as the desktop's own `pty_open` requires it: what this
        // phone gets back when it reattaches after its link drops.
        replay_ring_bytes: Some(arg(CMD, &args, "replayRingBytes")?),
        on_data: channel_arg(CMD, &args, "onData", out)?,
        on_exit: channel_arg(CMD, &args, "onExit", out)?,
    };
    let state = managed::<PtyState, _>(&app)?;
    let registry = managed::<WorkspaceRegistry, _>(&app)?;
    let id = desktop::open(
        app.clone(),
        &state,
        &registry,
        Owner::Remote(out.phone),
        request,
    )
    .await?;
    Ok(Reply::Json(Value::from(id)))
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
/// before it can type. Attaching claims no right to type: control follows
/// whoever actually types.
fn attach(limits: &SessionLimits, args: Args, out: Outbound) -> Result<Reply, String> {
    const CMD: &str = "remote_pty_attach";
    let args = json(CMD, args)?;
    let id: u32 = arg(CMD, &args, "id")?;
    let device = device_arg(CMD, &args)?;
    let on_data: Channel<Response> = channel_arg(CMD, &args, "onData", &out)?;
    let view = desktop::remote_attach(id)
        .ok_or_else(|| format!("{CMD}: pty {id} is not a shared live desktop session"))?;
    if view.owner != Owner::Desktop {
        return Err(format!(
            "{CMD}: pty {id} is a phone's own; it is written, sized and closed directly"
        ));
    }
    let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
    let connection = out.connection;
    attached().push(Attached {
        pty: id,
        connection,
        token,
        device,
        session: view.session.clone(),
    });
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

fn send_replay(
    on_data: &Channel<Response>,
    limits: &SessionLimits,
    replay: &Replay,
) -> tauri::Result<Live> {
    let clean = limits.replay(replay);
    send_json(
        on_data,
        &value!({"replay": "begin", "truncated": clean.truncated}),
    )?;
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
    let mut live = send_replay(&on_data, limits, &replay)?;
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
                live = send_replay(&on_data, limits, &replay)?;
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
