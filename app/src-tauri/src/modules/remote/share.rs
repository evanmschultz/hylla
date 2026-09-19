//! What every remote path onto a desktop terminal shares: the declared
//! filters, the sanitized replay, and the one-typist lease. `/ws` and `/rpc`
//! both go through here, so a phone on either can never out-type the other.

#[path = "absorb.rs"]
mod absorb;
#[path = "sanitize.rs"]
mod sanitize;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

use hylla_config::Cascade;

use super::server::RemoteError;
use crate::modules::pty::fanout::Replay;
use crate::modules::pty::{RemoteSession, RemoteWriteError};
use absorb::absorb_terminal_replies;
use sanitize::{OscPolicy, OutputSanitizer};

/// OSC selectors a phone may receive: comma-separated decimals.
pub const OSC_SELECTORS_KEY: &str = "remote_terminal.osc_selectors";
/// Bytes an OSC may run before it is discarded unforwarded.
pub const OSC_MAX_BYTES_KEY: &str = "remote_terminal.osc_max_bytes";
/// CSI parameter bytes scanned for a terminal reply in phone input.
pub const REPLY_HOLD_MAX_KEY: &str = "remote_terminal.reply_hold_max";

/// The declared filters every remote view of a desktop session runs through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SessionLimits {
    osc: OscPolicy,
    hold_max: usize,
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum Selectors {
    One(u32),
    Many(Vec<u32>),
    Listed(String),
}

impl SessionLimits {
    /// Every key is required once a bind is declared: an absent bound would
    /// be a compiled one.
    pub(super) fn declared(cascade: &Cascade) -> Result<Self, RemoteError> {
        let selectors: Vec<u32> = match required::<Selectors>(cascade, OSC_SELECTORS_KEY)? {
            Selectors::One(n) => vec![n],
            Selectors::Many(list) => list,
            Selectors::Listed(text) => text
                .split(',')
                .map(|entry| {
                    let entry = entry.trim();
                    let canonical = entry == "0"
                        || (entry.starts_with(|c: char| ('1'..='9').contains(&c))
                            && entry.bytes().all(|b| b.is_ascii_digit()));
                    canonical
                        .then(|| entry.parse::<u32>().ok())
                        .flatten()
                        .ok_or_else(|| RemoteError::InvalidLimit {
                            key: OSC_SELECTORS_KEY,
                            value: text.clone(),
                            reason: "every entry must be a decimal OSC selector",
                        })
                })
                .collect::<Result<_, _>>()?,
        };
        if selectors.is_empty() {
            return Err(RemoteError::InvalidLimit {
                key: OSC_SELECTORS_KEY,
                value: String::new(),
                reason: "no selector declared",
            });
        }
        Ok(Self {
            osc: OscPolicy {
                selectors: selectors.into(),
                max_bytes: positive(cascade, OSC_MAX_BYTES_KEY)?,
            },
            hold_max: positive(cascade, REPLY_HOLD_MAX_KEY)?,
        })
    }

    /// The snapshot through a fresh sanitizer; the returned `live` carries any
    /// string the snapshot left open into the stream that continues it.
    pub(super) fn replay(&self, replay: &Replay) -> CleanReplay {
        let mut sanitizer = OutputSanitizer::new(self.osc.clone());
        let mut bytes = Vec::with_capacity(replay.bytes.len());
        sanitizer.process(&replay.bytes, &mut bytes);
        CleanReplay {
            truncated: replay.truncated,
            bytes,
            live: Live(sanitizer),
        }
    }

    /// Replies the phone's xterm generated are removed per frame, then the
    /// rest goes through the desktop's own writer off the async runtime,
    /// since the PTY write can block while the child is not reading.
    pub(super) async fn write_input(
        &self,
        session: &RemoteSession,
        payload: &[u8],
    ) -> Result<(), RemoteWriteError> {
        let mut typed = Vec::with_capacity(payload.len());
        absorb_terminal_replies(payload, &mut typed, self.hold_max);
        if typed.is_empty() {
            return Ok(());
        }
        let session = session.clone();
        tokio::task::spawn_blocking(move || session.write(&typed))
            .await
            .unwrap_or_else(|e| Err(RemoteWriteError::Io(std::io::Error::other(e))))
    }
}

pub(super) struct CleanReplay {
    pub truncated: bool,
    pub bytes: Vec<u8>,
    pub live: Live,
}

/// One viewer's sanitizer state across live output.
pub(super) struct Live(OutputSanitizer);

impl Live {
    pub(super) fn clean(&mut self, chunk: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(chunk.len());
        self.0.process(chunk, &mut out);
        out
    }
}

fn required<T: serde::de::DeserializeOwned>(
    cascade: &Cascade,
    key: &'static str,
) -> Result<T, RemoteError> {
    cascade
        .resolve_optional::<T>(key)
        .map_err(RemoteError::Config)?
        .map(|r| r.value)
        .ok_or(RemoteError::Undeclared { key })
}

pub(super) fn positive(cascade: &Cascade, key: &'static str) -> Result<usize, RemoteError> {
    match required::<usize>(cascade, key)? {
        0 => Err(RemoteError::InvalidLimit {
            key,
            value: "0".to_owned(),
            reason: "must be at least 1",
        }),
        n => Ok(n),
    }
}

/// Numbers every remote connection, `/ws` and `/rpc` alike, so a refusal can
/// name which connection holds a session even when two share a device label.
static NEXT_CONNECTION: AtomicU64 = AtomicU64::new(1);

pub(super) fn next_connection() -> u64 {
    NEXT_CONNECTION.fetch_add(1, Ordering::Relaxed)
}

/// Who types into a desktop session.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(super) struct Holder {
    pub device: String,
    pub connection: u64,
}

/// Per session, so two phones can drive two different terminals but never
/// fight over one.
static TYPISTS: LazyLock<Mutex<HashMap<u32, Holder>>> = LazyLock::new(Mutex::default);

fn typists() -> MutexGuard<'static, HashMap<u32, Holder>> {
    TYPISTS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A typist refused because another connection holds the session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Held {
    pub id: u32,
    pub holder: Holder,
}

/// `session_held:` leads so the phone can offer a take-over without parsing
/// the rest.
impl std::fmt::Display for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "session_held: pty {} is being typed on by {:?} (connection {}); remote_pty_take_over moves the lease here",
            self.id, self.holder.device, self.holder.connection
        )
    }
}

/// Takes a free session, keeps one already held by `me`, refuses otherwise.
pub(super) fn claim(id: u32, me: &Holder) -> Result<(), Held> {
    let mut typists = typists();
    match typists.get(&id) {
        Some(holder) if holder.connection != me.connection => Err(Held {
            id,
            holder: holder.clone(),
        }),
        Some(_) => Ok(()),
        None => {
            typists.insert(id, me.clone());
            Ok(())
        }
    }
}

/// Moves the lease to `me`; the previous holder, if another connection.
pub(super) fn take_over(id: u32, me: &Holder) -> Option<Holder> {
    typists()
        .insert(id, me.clone())
        .filter(|previous| previous.connection != me.connection)
}

pub(super) fn holds(id: u32, connection: u64) -> bool {
    typists()
        .get(&id)
        .is_some_and(|h| h.connection == connection)
}

/// Frees `id` only if `connection` still holds it: a lease already taken over
/// belongs to the taker.
pub(super) fn release(id: u32, connection: u64) {
    let mut typists = typists();
    if typists.get(&id).is_some_and(|h| h.connection == connection) {
        typists.remove(&id);
    }
}
