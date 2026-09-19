//! PTY commands over RPC. A PTY the phone opens is marked as the phone's, and
//! only such a PTY takes its input, size and close from here.

use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use tauri::{AppHandle, Manager, Runtime, State};

use super::{channel, Args, Outbound, Reply, Table};
use crate::modules::pty::{self as desktop, OpenRequest, Owner, PtyState};
use crate::modules::workspace::WorkspaceRegistry;

/// The header the desktop UI names its PTY with on `pty_write`.
const PTY_ID_HEADER: &str = "x-pty-id";

pub(super) fn register<R: Runtime>(table: &mut Table, app: &AppHandle<R>) {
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

    let held = app.clone();
    table.add("pty_write", move |args, _| {
        let app = held.clone();
        blocking(move || {
            let (id, bytes) = raw_write(args)?;
            let state = managed::<PtyState, _>(&app)?;
            desktop::remote_write(&state, id, &bytes)?;
            Ok(Reply::Json(Value::Null))
        })
    });

    let held = app.clone();
    table.add("pty_resize", move |args, _| {
        let app = held.clone();
        blocking(move || {
            let args = json("pty_resize", args)?;
            let id = arg("pty_resize", &args, "id")?;
            let cols = arg("pty_resize", &args, "cols")?;
            let rows = arg("pty_resize", &args, "rows")?;
            let state = managed::<PtyState, _>(&app)?;
            desktop::remote_resize(&state, id, cols, rows)?;
            Ok(Reply::Json(Value::Null))
        })
    });

    let held = app.clone();
    table.add("pty_close", move |args, _| {
        let app = held.clone();
        async move {
            let args = json("pty_close", args)?;
            let id = arg("pty_close", &args, "id")?;
            let state = managed::<PtyState, _>(&app)?;
            desktop::remote_close(&state, id)?;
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
        on_data: channel_arg(CMD, &args, "onData", out)?,
        on_exit: channel_arg(CMD, &args, "onExit", out)?,
    };
    let state = managed::<PtyState, _>(&app)?;
    let registry = managed::<WorkspaceRegistry, _>(&app)?;
    let id = desktop::open(app.clone(), &state, &registry, Owner::Remote, request).await?;
    Ok(Reply::Json(Value::from(id)))
}

/// `pty_write`'s id travels as a header beside the raw keystrokes, as the
/// desktop UI invokes it.
fn raw_write(args: Args) -> Result<(u32, Vec<u8>), String> {
    let Args::Raw { headers, body } = args else {
        return Err("pty_write: expected raw body".to_owned());
    };
    let id = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(PTY_ID_HEADER))
        .and_then(|(_, value)| value.parse().ok())
        .ok_or_else(|| format!("pty_write: missing {PTY_ID_HEADER} header"))?;
    Ok((id, body))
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
