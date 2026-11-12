//! The page's way to Hylla's recovery store (`hylla-recovery`), which keeps
//! the words typed into a box until they are sent.
//!
//! Each call runs on a blocking thread: a write is answered only once it is
//! on disk, and that wait must never hold the thread that answers the page.

use std::sync::Arc;

use hylla_recovery::{DeleteAnswer, Generation, Loaded, Record, Store, WriteAnswer};
use tauri::State;

/// The store, or why it could not be opened. The app runs without it, and
/// each box says its words are not being kept.
pub struct RecoveryState(pub Result<Arc<Store>, String>);

impl RecoveryState {
    /// The store in `<data root>/drafts`.
    pub fn open(data_root: &std::path::Path) -> Self {
        let dir = data_root.join("drafts");
        Self(
            Store::open(&dir, hylla_recovery::unprotected)
                .map(Arc::new)
                .map_err(|e| e.to_string()),
        )
    }

    fn store(&self) -> Result<Arc<Store>, String> {
        self.0.clone()
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|e| format!("the recovery store's thread ended: {e}"))?
}

/// Every kept box, and this page's epoch.
#[tauri::command]
pub async fn hylla_recovery_load(state: State<'_, RecoveryState>) -> Result<Loaded, String> {
    let store = state.store()?;
    blocking(move || store.load().map_err(|e| e.to_string())).await
}

/// Keeps one box whole; answered once it is on disk.
#[tauri::command]
pub async fn hylla_recovery_write(
    state: State<'_, RecoveryState>,
    record: Record,
) -> Result<WriteAnswer, String> {
    let store = state.store()?;
    blocking(move || hylla_recovery::answer_write(&store, &record).map_err(|e| e.to_string())).await
}

/// Removes a box's record if it still holds the words that were sent.
#[tauri::command]
pub async fn hylla_recovery_delete(
    state: State<'_, RecoveryState>,
    key: String,
    sent: Generation,
) -> Result<DeleteAnswer, String> {
    let store = state.store()?;
    blocking(move || hylla_recovery::answer_delete(&store, &key, sent).map_err(|e| e.to_string()))
        .await
}
