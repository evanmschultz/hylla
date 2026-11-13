//! The phone's own recovery store (`hylla-recovery`): the words typed into a
//! box on this phone, kept on this phone until they are sent. They are this
//! device's, so the page reaches them here and never over the desktop link,
//! which may be down exactly when they matter.
//!
//! The folder and every file written into it are protected
//! `NSFileProtectionComplete`: a person's unsent words are unreadable while the
//! phone is locked. Apple: "cannot be read from or written to while the device
//! is locked or booting" (developer.apple.com/documentation/foundation/fileprotectiontype/complete).
//!
//! Each call runs on a blocking thread: a write is answered only once it is on
//! disk, and that wait must never hold the thread that answers the page.

use std::path::Path;
use std::sync::{Arc, OnceLock};

use hylla_recovery::{DeleteAnswer, Generation, Loaded, Purged, Record, Store, WriteAnswer};
use tauri::State;

/// The folder under the app's data directory.
pub const DIR: &str = "drafts";

/// The store, or why it could not be opened. It is opened in the setup hook,
/// which Tauri runs after it builds the window, so a page that asks first is
/// told the store is not open yet. The page then says its saved drafts could
/// not be opened, with a "Try again" that loads again (`app/src/lib/fieldDraft.ts`,
/// `sayNotOpened`); it never tries again by itself.
#[derive(Default)]
pub struct RecoveryState(OnceLock<Result<Arc<Store>, String>>);

impl RecoveryState {
    /// Opens the store in `<data_root>/drafts`. A failure, a data directory
    /// that could not be resolved among them, is kept, and every box then
    /// says its words are not being kept.
    pub fn open(&self, data_root: Result<&Path, String>) {
        let opened = data_root
            .map_err(|e| format!("the app's data directory: {e}"))
            .and_then(|root| open_store(&root.join(DIR)))
            .map(Arc::new);
        if let Err(e) = &opened {
            eprintln!("recovery store: not opened, so no box keeps its words: {e}");
        }
        // The setup hook runs once per app; a second open has nothing to add.
        let _ = self.0.set(opened);
    }

    /// The open store, or why there is none.
    pub(crate) fn store(&self) -> Result<Arc<Store>, String> {
        match self.0.get() {
            Some(opened) => opened.clone(),
            None => Err("the recovery store has not opened yet".to_owned()),
        }
    }
}

/// The store, with its folder protected before any page can write to it.
fn open_store(dir: &Path) -> Result<Store, String> {
    let store = Store::open(dir, protect).map_err(|e| e.to_string())?;
    protect(dir).map_err(|e| format!("protect the recovery folder {}: {e}", dir.display()))?;
    Ok(store)
}

/// Sets `NSFileProtectionComplete` on `path`, then reads it back, so a file
/// left at a weaker class is an error and never a quiet downgrade.
#[cfg(target_os = "ios")]
fn protect(path: &Path) -> std::io::Result<()> {
    use std::io;

    use objc2_foundation::{
        NSDictionary, NSFileManager, NSFileProtectionComplete, NSFileProtectionKey, NSString,
    };

    let path = path
        .to_str()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the path is not UTF-8"))?;
    let path = NSString::from_str(path);
    // SAFETY: both are Foundation's constant strings, alive for the whole process.
    let (key, complete) = unsafe { (NSFileProtectionKey, NSFileProtectionComplete) };
    // The value as the attribute dictionary's object type.
    let value = &***complete;
    let attributes = NSDictionary::from_slices(&[key], &[value]);
    let manager = NSFileManager::defaultManager();
    // SAFETY: the protection key takes a protection type, which `complete` is.
    unsafe { manager.setAttributes_ofItemAtPath_error(&attributes, &path) }
        .map_err(|e| io::Error::other(e.localizedDescription().to_string()))?;
    // The simulator does not enforce data protection, so what it reads back
    // proves nothing; a device is where the class is checked.
    if cfg!(target_abi = "sim") {
        return Ok(());
    }
    let read = manager
        .attributesOfItemAtPath_error(&path)
        .map_err(|e| io::Error::other(e.localizedDescription().to_string()))?;
    let kept = read.objectForKey(key);
    match kept.as_deref().and_then(|v| v.downcast_ref::<NSString>()) {
        Some(class) if class.isEqualToString(complete) => Ok(()),
        other => Err(io::Error::other(format!(
            "its file protection reads back as {other:?}, not {complete}"
        ))),
    }
}

/// Off iOS (the host build the tests run) there is no data protection to set.
#[cfg(not(target_os = "ios"))]
fn protect(path: &Path) -> std::io::Result<()> {
    hylla_recovery::unprotected(path)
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

/// Removes every record that cannot be read, and every unfinished write, so
/// signing the phone out leaves none of their words on it. For a sign-out
/// only: a record this build cannot read may still hold words a later build
/// could, and anywhere else it is left where it is.
///
/// The page calls it last: it stops its writes, loads, deletes each readable
/// record by the generation it was given, loads and deletes again while a
/// delete answers that a newer one was written, and then calls this, which
/// also takes a record that stopped being readable meanwhile.
#[tauri::command]
pub async fn hylla_recovery_remove_unreadable(
    state: State<'_, RecoveryState>,
) -> Result<Purged, String> {
    let store = state.store()?;
    blocking(move || store.remove_unreadable().map_err(|e| e.to_string())).await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page that asks before the setup hook ran is told so, never handed an
    /// empty store that would say nothing is kept.
    #[test]
    fn a_store_not_opened_yet_says_so() {
        let state = RecoveryState::default();
        let err = state.store().err().expect("an unopened store answered");
        assert!(err.contains("not opened yet"), "{err}");
    }

    /// A data directory the phone could not resolve leaves no store, and
    /// every command says why.
    #[test]
    fn an_unresolved_data_directory_is_said_by_every_command() {
        let state = RecoveryState::default();
        state.open(Err("no home".to_owned()));
        let err = state
            .store()
            .err()
            .expect("a store without a folder answered");
        assert!(
            err.contains("data directory") && err.contains("no home"),
            "{err}"
        );
    }

    /// The phone's store keeps a write across a reopen, as a relaunch reads it.
    #[test]
    fn a_write_is_read_back_after_the_store_opens_again() {
        let root = tempdir("reopen");
        let first = RecoveryState::default();
        first.open(Ok(&root));
        let store = first.store().expect("the store opened");
        let epoch = store.load().expect("load").epoch;
        let record = Record {
            key: "comment/card-1".into(),
            generation: Generation { epoch, seq: 1 },
            moved_from: None,
            body: serde_json::json!({ "text": "typed on the phone" }),
        };
        assert_eq!(
            hylla_recovery::answer_write(&store, &record).expect("write"),
            WriteAnswer::Written
        );
        drop(store);
        drop(first);

        let second = RecoveryState::default();
        second.open(Ok(&root));
        let loaded = second.store().expect("reopened").load().expect("load");
        assert_eq!(loaded.records, vec![record]);
        assert!(root.join(DIR).is_dir(), "the store is not under drafts/");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A sign-out deletes each readable box by its generation, then removes
    /// what cannot be read: no typed word is left under drafts/.
    #[test]
    fn a_sign_out_leaves_no_typed_word_on_the_phone() {
        let root = tempdir("sign-out");
        let state = RecoveryState::default();
        state.open(Ok(&root));
        let store = state.store().expect("the store opened");
        let epoch = store.load().expect("load").epoch;
        let sent = Generation { epoch, seq: 1 };
        let record = Record {
            key: "comment/card-1".into(),
            generation: sent,
            moved_from: None,
            body: serde_json::json!({ "text": "typed on the phone" }),
        };
        hylla_recovery::answer_write(&store, &record).expect("write");
        let drafts = root.join(DIR);
        let torn = drafts.join(format!(
            "{}.json",
            hylla_recovery::key_hash("comment/card-2")
        ));
        std::fs::write(&torn, b"{\"format\":1,\"body\":{\"text\":\"typed on").expect("torn");

        let loaded = store.load().expect("load");
        for kept in &loaded.records {
            assert_eq!(
                hylla_recovery::answer_delete(&store, &kept.key, kept.generation).expect("delete"),
                DeleteAnswer::Removed
            );
        }
        assert_eq!(loaded.unreadable.len(), 1);
        let purged = store.remove_unreadable().expect("purge");
        assert_eq!(purged.removed, 1, "{purged:?}");
        assert!(purged.left.is_empty(), "{:?}", purged.left);

        for entry in std::fs::read_dir(&drafts).expect("list drafts") {
            let path = entry.expect("entry").path();
            let bytes = std::fs::read(&path).expect("read");
            assert!(
                !bytes.windows(8).any(|w| w == b"typed on"),
                "{} still holds typed words",
                path.display()
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    fn tempdir(name: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "hylla-mobile-recovery-{name}-{}",
            std::process::id()
        ));
        // Left by an earlier run that died first; absent is the usual case.
        let _ = std::fs::remove_dir_all(&path);
        path
    }
}
