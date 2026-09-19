//! Desktop events forwarded to a listening phone.

use tauri::{AppHandle, Runtime};

use super::Table;

pub(super) fn register<R: Runtime>(_table: &mut Table, _app: &AppHandle<R>) {}
