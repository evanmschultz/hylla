//! Board names held by the test dev server with no `hylla serve` behind them.
//!
//! The pickers offer a session only while its name is held, so an end-to-end
//! spec that needs many offered names asks the dev server to hold them. A
//! hold is the same lock a serve takes, and the name is bound as a serve's
//! is. Compiled only with the `devserver` feature: the shipped app has no
//! door that takes a name's lock.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use hylla_settings::{BoardNameClaim, BoardNameClaimError, SettingsDb, SettingsError};

/// The names this process holds, each by its lock in `dir`.
#[derive(Debug)]
pub struct NameHolds {
    /// The board sessions folder, where every serve holds its name.
    dir: PathBuf,
    /// Each held name and its lock. Dropping a lock lets the name go.
    held: Mutex<BTreeMap<String, BoardNameClaim>>,
}

/// Why names could not be held.
#[derive(Debug, thiserror::Error)]
pub enum NameHoldError {
    /// A name asked for is not a board name, so nothing was held.
    #[error(
        "{name:?} holds something other than lowercase ASCII letters, digits, '-', '_' and '.', so no name was held"
    )]
    InvalidName {
        /// The name as given.
        name: String,
    },
    /// A lock could not be taken: another process holds the name, or the
    /// folder cannot be used.
    #[error(transparent)]
    Claim(#[from] BoardNameClaimError),
    /// A name could not be bound.
    #[error(transparent)]
    Settings(#[from] SettingsError),
    /// The thread taking the locks did not finish.
    #[error("the board name locks were not taken: {0}")]
    Join(#[from] tokio::task::JoinError),
}

impl NameHolds {
    /// Holds names by their locks in `dir`, the board sessions folder.
    #[must_use]
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            held: Mutex::default(),
        }
    }

    fn held(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, BoardNameClaim>> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Holds each of `names` and binds it in `settings`, as a starting serve
    /// does, and answers the names held, each once, in the order asked. A
    /// name already held here is answered as held and not claimed again: a
    /// second lock from this process would be refused.
    ///
    /// Two calls at once that share a new name would both claim it, so the
    /// caller runs one call at a time; the router does under its settings
    /// write lock.
    ///
    /// # Errors
    /// [`NameHoldError::InvalidName`] before anything is written. On any other
    /// failure the locks this call took are let go; names it already bound
    /// stay bound, as an ended serve's do.
    pub async fn hold(
        &self,
        settings: &SettingsDb,
        names: &[String],
    ) -> Result<Vec<String>, NameHoldError> {
        if let Some(bad) = names
            .iter()
            .find(|n| !hylla_config::is_board_name(n.as_str()))
        {
            return Err(NameHoldError::InvalidName { name: bad.clone() });
        }
        let mut asked: Vec<String> = Vec::new();
        for name in names {
            if !asked.contains(name) {
                asked.push(name.clone());
            }
        }
        let new: Vec<String> = {
            let held = self.held();
            asked
                .iter()
                .filter(|n| !held.contains_key(n.as_str()))
                .cloned()
                .collect()
        };
        // Each claim opens, locks and writes a file.
        let dir = self.dir.clone();
        let claims = tokio::task::spawn_blocking(move || {
            new.iter()
                .map(|name| hylla_settings::claim_board_name(&dir, name))
                .collect::<Result<Vec<_>, _>>()
        })
        .await??;
        for claim in &claims {
            let name = claim.name();
            settings
                .board_identity_bind(name, &format!("test-hold-{name}"))
                .await?;
        }
        let mut held = self.held();
        for claim in claims {
            held.insert(claim.name().to_owned(), claim);
        }
        Ok(asked)
    }

    /// Lets go of each of `names` this process holds and answers the names
    /// let go, in the order asked. A name not held here is skipped. Each stays
    /// bound, so it stays on the board's list of sessions to remove, as an
    /// ended serve's does.
    pub fn release(&self, names: &[String]) -> Vec<String> {
        let mut held = self.held();
        names
            .iter()
            .filter(|name| held.remove(name.as_str()).is_some())
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn settings() -> SettingsDb {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_board_sessions()
            .await
            .expect("window");
        settings
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|&n| n.to_owned()).collect()
    }

    /// Held names are bound and locked; a name held twice is answered once
    /// and not claimed again; released names are free and stay bound.
    #[tokio::test]
    async fn a_held_name_is_locked_and_bound_until_released() {
        let settings = settings().await;
        let dir = tempfile::tempdir().expect("sessions");
        let holds = NameHolds::new(dir.path().to_path_buf());

        let asked = names(&["hold-a", "hold-b", "hold-a"]);
        assert_eq!(
            holds.hold(&settings, &asked).await.expect("hold"),
            names(&["hold-a", "hold-b"])
        );
        assert_eq!(
            holds
                .hold(&settings, &names(&["hold-b", "hold-c"]))
                .await
                .expect("hold again"),
            names(&["hold-b", "hold-c"])
        );
        for name in ["hold-a", "hold-b", "hold-c"] {
            assert!(
                matches!(
                    hylla_settings::claim_board_name(dir.path(), name),
                    Err(BoardNameClaimError::Taken { .. })
                ),
                "{name} is held"
            );
            assert!(
                settings.board_identity(name).await.expect("read").is_some(),
                "{name} is bound"
            );
        }

        assert_eq!(
            holds.release(&names(&["hold-a", "hold-b", "hold-c", "never-held"])),
            names(&["hold-a", "hold-b", "hold-c"])
        );
        for name in ["hold-a", "hold-b", "hold-c"] {
            drop(hylla_settings::claim_board_name(dir.path(), name).expect("free once released"));
            assert!(
                settings.board_identity(name).await.expect("read").is_some(),
                "{name} stays bound"
            );
        }
    }

    /// A call naming one bad name holds and binds none of its names.
    #[tokio::test]
    async fn a_bad_name_holds_nothing() {
        let settings = settings().await;
        let dir = tempfile::tempdir().expect("sessions");
        let holds = NameHolds::new(dir.path().to_path_buf());

        match holds
            .hold(&settings, &names(&["hold-good", "../hold-bad"]))
            .await
        {
            Err(NameHoldError::InvalidName { name }) => assert_eq!(name, "../hold-bad"),
            other => panic!("expected InvalidName, got {other:?}"),
        }
        assert_eq!(
            settings.board_identity("hold-good").await.expect("read"),
            None
        );
        drop(hylla_settings::claim_board_name(dir.path(), "hold-good").expect("not held"));
    }

    /// A name another holder has locked is refused, and the names this call
    /// had already locked are let go.
    #[tokio::test]
    async fn a_refused_claim_lets_go_of_this_calls_locks() {
        let settings = settings().await;
        let dir = tempfile::tempdir().expect("sessions");
        let holds = NameHolds::new(dir.path().to_path_buf());
        let other = hylla_settings::claim_board_name(dir.path(), "hold-taken").expect("other");

        assert!(matches!(
            holds
                .hold(&settings, &names(&["hold-first", "hold-taken"]))
                .await,
            Err(NameHoldError::Claim(BoardNameClaimError::Taken { .. }))
        ));
        drop(hylla_settings::claim_board_name(dir.path(), "hold-first").expect("let go"));
        drop(other);
    }
}
