//! Which sessions count as recent: those connected within the last
//! `shown_days` days, as one declared `settings` row
//! ([`BOARD_SESSIONS_KEY`]).
//!
//! The window alone does not decide whom the recipient picker offers: the
//! core offers a session only while an agent holds its name. The window says
//! which sessions the person may remove from the list, and which sessions no
//! agent record holds may still be offered by their lock.
//!
//! Shipped as seeded, editable data (`seed/board_sessions.json`), never a
//! compiled number: how far back a session still counts as recent is the
//! user's to declare.

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::seed::{SeedRow, seed_set};
use crate::util;
use crate::{BoardIdentity, SettingsDb, SettingsError};

/// The `settings` key holding [`BoardSessions`].
pub const BOARD_SESSIONS_KEY: &str = "board.sessions";

const SEED_BOARD_SESSIONS: &str = include_str!("../seed/board_sessions.json");

/// How long a session counts as recent after it last connected.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardSessions {
    /// Whole days since a session last connected for it to be listed. At
    /// least one, so a session that is connected now is always listed.
    pub shown_days: u32,
}

impl BoardSessions {
    /// Refuses a window that would hide every session, even one connected
    /// now.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardSessions`] saying why.
    pub fn check(&self) -> Result<(), SettingsError> {
        if self.shown_days == 0 {
            return Err(SettingsError::InvalidBoardSessions {
                reason: "shown_days is 0, so the To list would show no session, \
                         not even one connected now; use 1 day or more",
            });
        }
        Ok(())
    }

    /// Whether `identity` connected within the window, as of `now`.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a time Hylla wrote that does not
    /// parse: neither listing nor hiding the session would be true.
    pub fn shows(
        &self,
        identity: &BoardIdentity,
        now: OffsetDateTime,
    ) -> Result<bool, SettingsError> {
        let seen = OffsetDateTime::parse(&identity.last_seen, &Rfc3339).map_err(|e| {
            SettingsError::CorruptRow(format!(
                "settings `{}{}`: last_seen {:?}: {e}",
                crate::BOARD_IDENTITY_KEY_PREFIX,
                identity.name,
                identity.last_seen
            ))
        })?;
        Ok(now - seen <= time::Duration::days(i64::from(self.shown_days)))
    }
}

/// The shipped window, parsed and checked; a malformed seed is a build defect
/// surfaced as a typed error.
///
/// # Errors
/// [`SettingsError::Json`] when the seed does not parse;
/// [`SettingsError::InvalidBoardSessions`] when it would be refused.
pub fn shipped_board_sessions() -> Result<BoardSessions, SettingsError> {
    let shipped: BoardSessions = serde_json::from_str(SEED_BOARD_SESSIONS)?;
    shipped.check()?;
    Ok(shipped)
}

impl SettingsDb {
    /// Writes the shipped window unless it was seeded before, so a user's
    /// edit or removal survives every later open. Returns the count inserted.
    ///
    /// # Errors
    /// A malformed shipped seed, timestamp, or driver failures.
    pub async fn seed_default_board_sessions(&self) -> Result<usize, SettingsError> {
        let value = serde_json::to_string(&shipped_board_sessions()?)?;
        let now = util::now_rfc3339()?;
        seed_set(
            self.conn(),
            "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO NOTHING",
            vec![SeedRow {
                key: BOARD_SESSIONS_KEY.to_owned(),
                params: vec![
                    crate::db::Value::Text(BOARD_SESSIONS_KEY.to_owned()),
                    crate::db::Value::Text(value),
                    crate::db::Value::Text(now.clone()),
                ],
            }],
            &now,
        )
        .await
    }

    /// The declared window; `None` when the row is absent.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row that does not parse or that
    /// [`BoardSessions::check`] refuses; driver failures otherwise.
    pub async fn board_sessions(&self) -> Result<Option<BoardSessions>, SettingsError> {
        let Some(entry) = self.setting_get(BOARD_SESSIONS_KEY).await? else {
            return Ok(None);
        };
        let corrupt = |e: &dyn std::fmt::Display| {
            SettingsError::CorruptRow(format!("settings `{BOARD_SESSIONS_KEY}`: {e}"))
        };
        let declared: BoardSessions =
            serde_json::from_value(entry.value).map_err(|e| corrupt(&e))?;
        declared.check().map_err(|e| corrupt(&e))?;
        Ok(Some(declared))
    }

    /// The sessions connected within the declared window, by name. The
    /// person may remove each; which of them the recipient picker offers is
    /// decided by who holds a name now. With no session on the board there is
    /// nothing to decide, so no window is needed.
    ///
    /// # Errors
    /// [`SettingsError::Undeclared`] when a session is on the board and no
    /// window is declared: listing every one, or none, would be a guess. As
    /// [`Self::board_sessions`] and [`Self::board_identities`] otherwise.
    pub async fn board_sessions_shown(&self) -> Result<Vec<BoardIdentity>, SettingsError> {
        let identities = self.board_identities().await?;
        if identities.is_empty() {
            return Ok(identities);
        }
        let window = self
            .board_sessions()
            .await?
            .ok_or(SettingsError::Undeclared {
                key: BOARD_SESSIONS_KEY,
                what: "the recipient picker cannot tell which sessions to list",
            })?;
        let now = OffsetDateTime::now_utc();
        let mut shown = Vec::new();
        for identity in identities {
            if window.shows(&identity, now)? {
                shown.push(identity);
            }
        }
        Ok(shown)
    }

    /// Declares the window, replacing any earlier declaration. A refused
    /// window writes nothing.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardSessions`], serialization, timestamp, or
    /// driver failures.
    pub async fn board_sessions_set(&self, sessions: &BoardSessions) -> Result<(), SettingsError> {
        sessions.check()?;
        self.setting_set(BOARD_SESSIONS_KEY, &serde_json::to_value(sessions)?)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(at: &str) -> BoardIdentity {
        BoardIdentity {
            name: "orch".to_owned(),
            uuid: "u-orch".to_owned(),
            bound_at: "2026-01-01T00:00:00Z".to_owned(),
            last_seen: at.to_owned(),
        }
    }

    fn at(stamp: &str) -> OffsetDateTime {
        OffsetDateTime::parse(stamp, &Rfc3339).expect("stamp")
    }

    /// The shipped window lands once and a user's edit survives a reseed; a
    /// window of no days is refused and writes nothing.
    #[tokio::test]
    async fn the_window_is_seeded_once_and_zero_is_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(db.board_sessions().await.expect("read"), None);
        assert_eq!(db.seed_default_board_sessions().await.expect("seed"), 1);
        assert_eq!(
            db.board_sessions().await.expect("read"),
            Some(shipped_board_sessions().expect("shipped"))
        );
        let edited = BoardSessions { shown_days: 2 };
        db.board_sessions_set(&edited).await.expect("edit");
        db.seed_default_board_sessions().await.expect("reseed");
        assert_eq!(
            db.board_sessions().await.expect("read"),
            Some(edited.clone())
        );
        let e = db
            .board_sessions_set(&BoardSessions { shown_days: 0 })
            .await
            .expect_err("zero");
        assert!(
            matches!(e, SettingsError::InvalidBoardSessions { .. }),
            "{e:?}"
        );
        assert!(e.is_declaration_refusal(), "the caller's to fix");
        assert_eq!(db.board_sessions().await.expect("read"), Some(edited));
    }

    /// A session is shown up to exactly `shown_days` after it last connected,
    /// and not a second later; a time that does not parse is refused, never
    /// guessed either way.
    #[test]
    fn a_session_is_shown_for_exactly_the_declared_days() {
        let window = BoardSessions { shown_days: 3 };
        let now = at("2026-10-12T12:00:00Z");
        let shows = |stamp| window.shows(&seen(stamp), now).expect("a time");
        assert!(shows("2026-10-12T11:59:00Z"));
        assert!(shows("2026-10-09T12:00:00Z"));
        assert!(!shows("2026-10-09T11:59:59Z"));
        let e = window
            .shows(&seen("not a time"), now)
            .expect_err("unreadable");
        assert!(
            matches!(&e, SettingsError::CorruptRow(m) if m.contains("board.identity.orch")),
            "{e:?}"
        );
    }

    /// With a session on the board and no window declared, the list refuses
    /// and names the row and how to restore it; with no session there is
    /// nothing to decide. A declared window lists only recent sessions.
    #[tokio::test]
    async fn the_list_refuses_without_a_window_once_a_session_is_on_the_board() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(db.board_sessions_shown().await.expect("no sessions"), []);
        db.board_identity_bind("orch", "u-orch")
            .await
            .expect("bind");
        let e = db.board_sessions_shown().await.expect_err("undeclared");
        assert!(
            matches!(e, SettingsError::Undeclared { key, .. } if key == BOARD_SESSIONS_KEY),
            "{e:?}"
        );
        assert!(
            e.to_string()
                .contains("hylla settings reset board.sessions"),
            "{e}"
        );
        db.seed_default_board_sessions().await.expect("seed");
        let shown: Vec<String> = db
            .board_sessions_shown()
            .await
            .expect("declared")
            .into_iter()
            .map(|i| i.name)
            .collect();
        assert_eq!(shown, ["orch"]);
    }
}
