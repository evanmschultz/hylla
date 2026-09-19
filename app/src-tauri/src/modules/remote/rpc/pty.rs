//! PTY commands over RPC.

use tauri::{AppHandle, Runtime};

use super::{Reply, Table};
use crate::modules::pty as desktop;

pub(super) fn register<R: Runtime>(table: &mut Table, _app: &AppHandle<R>) {
    table.add("pty_list_shells", |_, _| async {
        serde_json::to_value(desktop::pty_list_shells())
            .map(Reply::Json)
            .map_err(|e| e.to_string())
    });
}
