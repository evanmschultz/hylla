//! One live session per board name (DL-438 item 5): a `hylla serve
//! --board-channel <name>` holds an OS lock on a file named for its name
//! while it runs, so a second serve on the same name is refused at start and
//! the person cannot take a connected session off the board.
//!
//! The OS lets go of the lock when the holder ends however it ends, so a
//! crashed session never keeps its name. The file is never removed: a lock on
//! a file that stays put cannot be lost to one that replaced it.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{Read as _, Seek as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// How many times a claim looks again at a lock it found held, and how long
/// it waits between looks. WHY: the desktop holds a free name's lock for the
/// instant it takes a session off the board, so a serve starting in that
/// instant must wait it out rather than be refused. A live serve holds its
/// lock for its whole life, so waiting longer than this never frees it.
const RETRIES: u32 = 20;
const RETRY_GAP: Duration = Duration::from_millis(25);

/// One live serve's hold on its board name, kept for as long as the serve
/// lives.
#[derive(Debug)]
pub struct BoardNameClaim {
    name: String,
    // Held, never read: while it is open the name is this serve's.
    _lock: File,
}

impl BoardNameClaim {
    /// The literal name this hold is on.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }
}

/// The person's hold on a free name while a session is taken off the board:
/// no serve can claim the name until it is dropped.
#[derive(Debug)]
pub struct BoardNameHold {
    _lock: File,
}

/// Who holds a board name, as its lock file says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardNameHolder {
    /// The serve's process id.
    pub pid: u32,
    /// When it took the name, RFC 3339.
    pub started_at: String,
    /// The folder it was started in, which names the project its session
    /// works in.
    pub cwd: String,
}

impl std::fmt::Display for BoardNameHolder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "hylla serve pid {} holds it, started {} in {}",
            self.pid, self.started_at, self.cwd
        )
    }
}

/// Why a board name could not be claimed or held.
#[derive(Debug, thiserror::Error)]
pub enum BoardNameClaimError {
    /// Another live process holds the name.
    #[error(
        "--board-channel {name} is already connected: {}. Close that session first, or start \
         this one under another name",
        match holder {
            Some(h) => h.to_string(),
            None => "another Hylla process holds it right now".to_owned(),
        }
    )]
    Taken {
        /// The name asked for.
        name: String,
        /// Who holds it; `None` while it has not said who it is.
        holder: Option<BoardNameHolder>,
    },
    /// The name is not a board name, so no file may be named for it.
    #[error(
        "{name:?} holds something other than lowercase ASCII letters, digits, '-', '_' and '.'"
    )]
    InvalidName {
        /// The name as given.
        name: String,
    },
    /// The lock file could not be made, locked, read or written.
    #[error("could not {op} the board name lock {path}: {source}")]
    Io {
        /// What failed.
        op: &'static str,
        /// The lock file or its folder.
        path: PathBuf,
        /// Why.
        #[source]
        source: std::io::Error,
    },
}

fn io(op: &'static str, path: &Path) -> impl FnOnce(std::io::Error) -> BoardNameClaimError {
    let path = path.to_path_buf();
    move |source| BoardNameClaimError::Io { op, path, source }
}

/// Opens `name`'s lock file in `dir` and takes its lock, looking again for a
/// moment when it is held. Answers the open file, locked, or who holds it.
fn lock(dir: &Path, name: &str) -> Result<File, BoardNameClaimError> {
    if !hylla_config::is_board_name(name) {
        return Err(BoardNameClaimError::InvalidName {
            name: name.to_owned(),
        });
    }
    std::fs::create_dir_all(dir).map_err(io("create", dir))?;
    let path = dir.join(format!("{name}.lock"));
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(io("open", &path))?;
    let mut tries = 0;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(TryLockError::WouldBlock) if tries < RETRIES => {
                tries += 1;
                std::thread::sleep(RETRY_GAP);
            }
            Err(TryLockError::WouldBlock) => {
                let mut said = String::new();
                file.read_to_string(&mut said).map_err(io("read", &path))?;
                return Err(BoardNameClaimError::Taken {
                    name: name.to_owned(),
                    holder: serde_json::from_str(&said).ok(),
                });
            }
            Err(TryLockError::Error(e)) => return Err(io("lock", &path)(e)),
        }
    }
}

/// Rewrites the locked `file` to say `said`.
fn say(file: &mut File, path: &Path, said: &str) -> Result<(), BoardNameClaimError> {
    file.set_len(0).map_err(io("write", path))?;
    file.rewind().map_err(io("write", path))?;
    file.write_all(said.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(io("write", path))
}

/// Takes `name` for this serve, in `dir` (the data root's board sessions
/// folder), and writes who holds it, refusing when another live process
/// already holds it.
///
/// # Errors
/// [`BoardNameClaimError::Taken`] naming the live holder;
/// [`BoardNameClaimError::InvalidName`] for a name no file may carry;
/// [`BoardNameClaimError::Io`] when the folder or file cannot be used.
pub fn claim_board_name(dir: &Path, name: &str) -> Result<BoardNameClaim, BoardNameClaimError> {
    let mut file = lock(dir, name)?;
    let path = dir.join(format!("{name}.lock"));
    let holder = BoardNameHolder {
        pid: std::process::id(),
        started_at: OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .map_err(|e| io("write", &path)(std::io::Error::other(e)))?,
        cwd: std::env::current_dir()
            .map(|d| d.display().to_string())
            .unwrap_or_else(|_| "an unreadable folder".to_owned()),
    };
    let said = serde_json::to_string(&holder).map_err(|e| io("write", &path)(e.into()))?;
    say(&mut file, &path, &said)?;
    Ok(BoardNameClaim {
        name: name.to_owned(),
        _lock: file,
    })
}

/// Holds `name` while it is free, so no serve takes it until the hold is
/// dropped; refuses while a live session holds it. Clears the last holder's
/// words, so a serve refused in this instant names no session that ended.
///
/// # Errors
/// As [`claim_board_name`].
pub fn hold_free_board_name(dir: &Path, name: &str) -> Result<BoardNameHold, BoardNameClaimError> {
    let mut file = lock(dir, name)?;
    say(&mut file, &dir.join(format!("{name}.lock")), "")?;
    Ok(BoardNameHold { _lock: file })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A name one serve holds is refused to the next, which is told who
    /// holds it, and cannot be held for removal; once the holder lets go,
    /// the name is free again. A name no file may carry is refused.
    #[test]
    fn a_held_name_is_refused_naming_its_holder_until_it_is_let_go() {
        let dir = tempfile::tempdir().expect("tempdir");
        let first = claim_board_name(dir.path(), "orch").expect("first");
        assert_eq!(first.name(), "orch");
        for refused in [
            claim_board_name(dir.path(), "orch").map(drop),
            hold_free_board_name(dir.path(), "orch").map(drop),
        ] {
            match refused {
                Err(BoardNameClaimError::Taken {
                    name,
                    holder: Some(holder),
                }) => {
                    assert_eq!(name, "orch");
                    assert_eq!(holder.pid, std::process::id());
                }
                other => panic!("expected Taken with its holder, got {other:?}"),
            }
        }
        claim_board_name(dir.path(), "planner").expect("another name is free");
        drop(first);
        let held = hold_free_board_name(dir.path(), "orch").expect("free once let go");
        match claim_board_name(dir.path(), "orch") {
            Err(BoardNameClaimError::Taken { holder: None, .. }) => {}
            other => panic!("a held name names no ended session, got {other:?}"),
        }
        drop(held);
        claim_board_name(dir.path(), "orch").expect("free once the hold ends");
        assert!(matches!(
            claim_board_name(dir.path(), "../orch"),
            Err(BoardNameClaimError::InvalidName { .. })
        ));
    }

    /// A claim made while the person holds the name for a removal waits the
    /// hold out instead of being refused.
    #[test]
    fn a_claim_waits_out_a_short_hold() {
        let dir = tempfile::tempdir().expect("tempdir");
        let held = hold_free_board_name(dir.path(), "orch").expect("hold");
        let release = std::thread::spawn(move || {
            std::thread::sleep(RETRY_GAP * 3);
            drop(held);
        });
        claim_board_name(dir.path(), "orch").expect("claimed once the hold ended");
        release.join().expect("join");
    }
}
