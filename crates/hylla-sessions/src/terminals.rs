//! The desktop app's terminals as every surface names them: the app, its
//! phone, the CLI and MCP. Each is a daemon session named for the terminal's
//! id, so a terminal is listed and closed by the same number everywhere.

use std::path::Path;
use std::time::Duration;

use crate::client::{self, ClientError};
use crate::proto::Listed;

const PREFIX: &str = "desktop-";

/// The name a terminal a phone opened is held under. Its number comes from the
/// same count as the desktop's, so no two terminals share one.
const PHONE_PREFIX: &str = "phone-";

/// The daemon session terminal `id` runs in.
pub fn session_name(id: u32) -> String {
    format!("{PREFIX}{id}")
}

/// Who opened a terminal, as its session name says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opener {
    Desktop,
    Phone,
}

/// Who opened the terminal a daemon session is, and its number; `None` for a
/// session the desktop app did not name.
pub fn parse(session: &str) -> Option<(Opener, u32)> {
    let (opener, digits) = match session.strip_prefix(PREFIX) {
        Some(digits) => (Opener::Desktop, digits),
        None => (Opener::Phone, session.strip_prefix(PHONE_PREFIX)?),
    };
    // Only the form a name is written in, so one terminal has one name.
    if digits.is_empty() || (digits.len() > 1 && digits.starts_with('0')) {
        return None;
    }
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok().map(|id| (opener, id))
}

/// The terminal a daemon session is, whoever opened it.
pub fn id_of(session: &str) -> Option<u32> {
    parse(session).map(|(_, id)| id)
}

/// One terminal as the daemon lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Terminal {
    pub id: u32,
    pub listed: Listed,
}

/// Every terminal the daemon on `socket` holds, by id, and every session it
/// holds that is no terminal of the app's, so nothing it runs goes unlisted.
pub fn list(socket: &Path, timeout: Duration) -> Result<(Vec<Terminal>, Vec<Listed>), ClientError> {
    let mut terminals = Vec::new();
    let mut others = Vec::new();
    for listed in client::list(socket, timeout)? {
        match id_of(&listed.session) {
            Some(id) => terminals.push(Terminal { id, listed }),
            None => others.push(listed),
        }
    }
    terminals.sort_by_key(|t| t.id);
    Ok((terminals, others))
}

/// What closing a terminal did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closed {
    /// Its shell was running and is hung up: it and everything in it got
    /// SIGHUP, whatever ignored that is killed after the grace, and the
    /// session goes when the shell does.
    HungUp { pid: u32 },
    /// Its shell had already ended; the session is forgotten now.
    Forgotten,
}

#[derive(Debug, thiserror::Error)]
pub enum CloseError {
    #[error("there is no terminal {0}; list the terminals to see which are running")]
    NoSuchTerminal(u32),
    #[error(transparent)]
    Client(#[from] ClientError),
}

/// Ends terminal `id`: a running shell is hung up, as closing its window does,
/// and whatever is still running in its session `grace` later is killed; an
/// ended one is forgotten.
pub fn close(
    socket: &Path,
    id: u32,
    grace: Duration,
    timeout: Duration,
) -> Result<Closed, CloseError> {
    let found = client::list(socket, timeout)?
        .into_iter()
        .find(|l| id_of(&l.session) == Some(id))
        .ok_or(CloseError::NoSuchTerminal(id))?;
    if !client::dismiss(socket, &found.session, grace, timeout)? {
        return Err(CloseError::NoSuchTerminal(id));
    }
    Ok(match found.exited {
        None => Closed::HungUp { pid: found.pid },
        Some(_) => Closed::Forgotten,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_terminal_has_one_name_and_reads_back() {
        for id in [0, 1, 42, u32::MAX] {
            assert_eq!(id_of(&session_name(id)), Some(id));
        }
        // A terminal a phone opened is listed and closed by its number too.
        assert_eq!(id_of("phone-9"), Some(9));
        for other in [
            "desktop-",
            "desktop-01",
            "desktop-+1",
            "desktop-1x",
            "desktop- 1",
            "desktop-4294967296",
            "phone-01",
            "laptop-1",
            "s",
        ] {
            assert_eq!(id_of(other), None, "{other}");
        }
    }
}
