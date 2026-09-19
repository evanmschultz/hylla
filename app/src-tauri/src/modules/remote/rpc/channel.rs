//! Tauri `Channel` arguments carried to the phone as CH frames.

use tauri::{AppHandle, Runtime};

use super::Table;

pub(super) fn register<R: Runtime>(_table: &mut Table, _app: &AppHandle<R>) {}
