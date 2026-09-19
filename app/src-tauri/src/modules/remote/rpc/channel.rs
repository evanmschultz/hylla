//! Tauri `Channel` arguments carried to the phone as CH frames.

use std::sync::{Mutex, PoisonError};

use serde_json::Value;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{AppHandle, Runtime};

use super::super::server::MAX_WRITE_BUFFER;
use super::frames::DesktopFrame;
use super::{Outbound, PushError, Table};

/// Tauri's serialized form of a JS `Channel` (`ipc/channel.rs`
/// `IPC_PAYLOAD_PREFIX`, which the crate does not export).
const PREFIX: &str = "__CHANNEL__:";
/// Tag, channel and index precede a CH_RAW body.
const CH_RAW_HEAD: usize = 1 + 4 + 4;

pub(super) fn register<R: Runtime>(_table: &mut Table, _app: &AppHandle<R>) {}

/// A desktop `Channel` whose messages reach the phone's channel `value` names.
///
/// Sending never fails for a phone that is gone: a PTY's flusher stops at the
/// first failed send, and with it the fanout every other viewer reads from.
/// Output meant for a departed phone is dropped instead.
pub(super) fn remote<T>(value: &Value, out: &Outbound) -> Result<Channel<T>, String> {
    let invalid =
        || format!("invalid channel value `{value}`, expected a string in the `{PREFIX}ID` format");
    let id = value
        .as_str()
        .and_then(|s| s.strip_prefix(PREFIX))
        .and_then(|id| id.parse().ok())
        .ok_or_else(invalid)?;
    let sink = Sink {
        out: out.clone(),
        channel: id,
        next: Mutex::new(0),
    };
    Ok(Channel::new(move |body| sink.send(body)))
}

struct Sink {
    out: Outbound,
    channel: u32,
    /// Held across the push, so queue order is index order even when a PTY's
    /// flusher and its exit waiter send at once.
    next: Mutex<u32>,
}

impl Sink {
    fn send(&self, body: InvokeResponseBody) -> tauri::Result<()> {
        let mut next = self.next.lock().unwrap_or_else(PoisonError::into_inner);
        match body {
            InvokeResponseBody::Json(json) => {
                let payload = serde_json::from_str(&json)?;
                let frame = DesktopFrame::ChJson {
                    channel: self.channel,
                    index: *next,
                    payload,
                };
                *next = next.wrapping_add(1);
                self.push(&frame)
            }
            // A PTY chunk can outgrow one frame; the bytes are a stream, so
            // splitting them changes nothing the phone renders.
            InvokeResponseBody::Raw(bytes) => {
                let parts: Vec<&[u8]> = if bytes.is_empty() {
                    vec![&[]]
                } else {
                    bytes.chunks(MAX_WRITE_BUFFER - CH_RAW_HEAD).collect()
                };
                for part in parts {
                    let frame = DesktopFrame::ChRaw {
                        channel: self.channel,
                        index: *next,
                        bytes: part.to_vec(),
                    };
                    *next = next.wrapping_add(1);
                    self.push(&frame)?;
                }
                Ok(())
            }
        }
    }

    fn push(&self, frame: &DesktopFrame) -> tauri::Result<()> {
        match self.out.push(frame) {
            Ok(()) | Err(PushError::Closed) => Ok(()),
            Err(PushError::Unframable(e)) => Err(tauri::Error::Io(std::io::Error::other(e))),
        }
    }
}

/// Tauri ends a JS channel once the desktop drops its last handle; the phone
/// learns the same way.
impl Drop for Sink {
    fn drop(&mut self) {
        let index = *self.next.get_mut().unwrap_or_else(PoisonError::into_inner);
        let end = DesktopFrame::ChEnd {
            channel: self.channel,
            index,
        };
        if let Err(PushError::Unframable(e)) = self.out.push(&end) {
            log::warn!(
                "remote rpc: channel {} ended unannounced: {e}",
                self.channel
            );
        }
    }
}
