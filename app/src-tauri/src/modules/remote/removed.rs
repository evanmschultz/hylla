//! The keys of phones this desktop unpaired while it runs, so a phone that
//! proves one is told it was removed rather than given the uniform refusal.
//!
//! Process-wide, because a server is replaced whenever its networks change or
//! its settings are saved, and a phone dialling after either must still hear
//! why. Memory only: after a relaunch an unpaired phone gets the uniform
//! refusal, which is what it got before this existed. Bounded by the phones
//! unpaired in one run; a key paired again leaves the set.

use std::collections::HashSet;
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

use hylla_remote_link::handshake::KEY_LEN;

static REMOVED: LazyLock<Mutex<HashSet<[u8; KEY_LEN]>>> = LazyLock::new(Mutex::default);

fn removed() -> MutexGuard<'static, HashSet<[u8; KEY_LEN]>> {
    REMOVED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `public` was enrolled here and is not any more.
pub(super) fn note(public: [u8; KEY_LEN]) {
    removed().insert(public);
}

/// `public` is enrolled again.
pub(super) fn forget(public: &[u8; KEY_LEN]) {
    removed().remove(public);
}

/// Whether `public` was unpaired here since this process started.
pub(super) fn was(public: &[u8; KEY_LEN]) -> bool {
    removed().contains(public)
}
