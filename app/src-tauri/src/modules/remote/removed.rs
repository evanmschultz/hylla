//! The keys of devices this desktop unpaired, with when, so a device that
//! proves one is told it was removed rather than given the uniform refusal.
//!
//! One book per app, held as app state: a server is replaced whenever its
//! networks change or its settings are saved, and a device dialling after
//! either must still hear why. The host keeps it in settings.db
//! (`phone_link_removed`), so a device that was offline when it was unpaired is
//! still told after the desktop relaunches. A key paired again leaves the book;
//! a new desktop key empties it, since no device can reach the old one.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hylla_remote_link::handshake::KEY_LEN;
use tauri::{AppHandle, Runtime};

#[derive(Debug, Default)]
struct Keys {
    removed: HashMap<[u8; KEY_LEN], SystemTime>,
    /// The stored record has been read into `removed`: from then on the book is
    /// the truth, and the record is only ever written from it.
    loaded: bool,
}

/// What this desktop unpaired, and when.
#[derive(Debug, Default)]
pub struct RemovedBook {
    keys: Mutex<Keys>,
    /// Woken on every change, so the host writes it down at once rather than at
    /// its next pass: an unpair the desktop makes by itself has no other cue.
    changed: tokio::sync::Notify,
}

impl RemovedBook {
    fn keys(&self) -> MutexGuard<'_, Keys> {
        self.keys.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `public` was enrolled here and is not any more.
    pub(super) fn note(&self, public: [u8; KEY_LEN]) {
        self.keys().removed.insert(public, SystemTime::now());
        self.changed.notify_one();
    }

    /// `public` is enrolled again.
    pub(super) fn forget(&self, public: &[u8; KEY_LEN]) {
        if self.keys().removed.remove(public).is_some() {
            self.changed.notify_one();
        }
    }

    /// Every device pinned the old desktop key, so none can be told anything.
    pub(super) fn clear(&self) {
        let mut keys = self.keys();
        if !keys.removed.is_empty() {
            keys.removed.clear();
            self.changed.notify_one();
        }
    }

    /// Whether `public` was unpaired here and not paired again.
    pub(super) fn was(&self, public: &[u8; KEY_LEN]) -> bool {
        self.keys().removed.contains_key(public)
    }

    /// Whether the stored record has been read in yet.
    pub fn loaded(&self) -> bool {
        self.keys().loaded
    }

    /// Reads the stored record in, once: each key, by its 64-hex public half,
    /// and when it was removed in unix seconds. A key unpaired in this run
    /// keeps its own time. A key `enrolled` now is not removed, whatever the
    /// record says. A malformed key is skipped and named in the log.
    pub fn load(&self, stored: &BTreeMap<String, u64>, enrolled: &[[u8; KEY_LEN]]) {
        let mut keys = self.keys();
        for (hex, at) in stored {
            let Some(public) = decode(hex) else {
                log::error!("remote: a removed device's key in settings is not 64 hex: {hex}");
                continue;
            };
            if enrolled.contains(&public) {
                continue;
            }
            let at = UNIX_EPOCH
                .checked_add(Duration::from_secs(*at))
                .unwrap_or(UNIX_EPOCH);
            keys.removed.entry(public).or_insert(at);
        }
        keys.loaded = true;
    }

    /// The book as the stored record spells it.
    pub fn record(&self) -> BTreeMap<String, u64> {
        self.keys()
            .removed
            .iter()
            .map(|(public, at)| {
                let secs = at.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
                (hex(public), secs)
            })
            .collect()
    }

    /// Resolves at the next change since the last call.
    pub async fn changed(&self) {
        self.changed.notified().await;
    }
}

/// The app's book, or a book of the server's own where the app keeps none (a
/// bare test app): that one lasts as long as the server.
pub(super) fn of<R: Runtime>(app: &AppHandle<R>) -> Arc<RemovedBook> {
    tauri::Manager::try_state::<Arc<RemovedBook>>(app)
        .map_or_else(Arc::default, |book| book.inner().clone())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn decode(hex: &str) -> Option<[u8; KEY_LEN]> {
    let mut out = [0u8; KEY_LEN];
    if hex.len() != KEY_LEN * 2 || !hex.is_ascii() {
        return None;
    }
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(hex.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_loaded_record_keeps_its_times_skips_enrolled_and_malformed_keys_and_round_trips() {
        let book = RemovedBook::default();
        let (a, b, c) = ([1u8; KEY_LEN], [2u8; KEY_LEN], [3u8; KEY_LEN]);
        book.note(c);
        let noted = book.record()[&hex(&c)];
        let stored = BTreeMap::from([
            (hex(&a), 100),
            (hex(&b), 200),
            (hex(&c), 300),
            ("not hex".to_owned(), 1),
        ]);
        let before = book.loaded();
        book.load(&stored, &[b]);
        assert_eq!(
            (
                before,
                book.loaded(),
                book.was(&a),
                book.was(&b),
                book.record()
            ),
            (
                false,
                true,
                true,
                false,
                BTreeMap::from([(hex(&a), 100), (hex(&c), noted)]),
            )
        );
        book.forget(&a);
        book.clear();
        assert_eq!(book.record(), BTreeMap::new());
    }
}
