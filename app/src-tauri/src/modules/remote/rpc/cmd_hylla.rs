//! Hylla graph and settings commands over RPC.

use tauri::{AppHandle, Runtime};

use super::Table;

pub(super) fn register<R: Runtime>(_table: &mut Table, _app: &AppHandle<R>) {}
