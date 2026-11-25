//! Whether an agent whose work is done ends, so new work starts a fresh agent,
//! or is kept for more work: the board's switch, one declared `settings` row
//! ([`BOARD_FRESH_OR_KEPT_KEY`]), and the one read that resolves it for an
//! agent of a given type ([`SettingsDb::agent_fresh_or_kept`]).
//!
//! Shipped as seeded, editable data (`seed/board_fresh_or_kept.json`), never a
//! compiled value: the board ships fresh, so an agent's context stays small,
//! and the user may change it. An agent type may hold its own value, which
//! wins over the board ([`AgentTypeFreshOrKept`]).
//!
//! The value decides only the end of an agent whose work is done. Nothing here
//! ends or starts an agent: the end decision reads the resolved value.

use serde::{Deserialize, Serialize};

use crate::seed::{SeedRow, seed_set};
use crate::util;
use crate::{AgentTypeFreshOrKept, SettingsDb, SettingsError};

/// The `settings` key holding [`BoardFreshOrKept`].
pub const BOARD_FRESH_OR_KEPT_KEY: &str = "board.fresh_or_kept";

/// The field of [`BoardFreshOrKept`], named once for the refusal that cites it.
const AGENTS_FIELD: &str = "agents";

const SEED_BOARD_FRESH_OR_KEPT: &str = include_str!("../seed/board_fresh_or_kept.json");

/// What Hylla does with an agent whose work is done. A row is read through
/// [`FreshOrKept::declared`], so a refusal names the field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", try_from = "String")]
pub enum FreshOrKept {
    /// Hylla may end the agent, and new work gets a new agent.
    Fresh,
    /// The agent stays for more work when its work is done.
    Kept,
}

impl FreshOrKept {
    /// The spelling a row and a call carry.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            FreshOrKept::Fresh => "fresh",
            FreshOrKept::Kept => "kept",
        }
    }

    /// Reads a caller's spelling of the board's switch.
    ///
    /// # Errors
    /// [`SettingsError::InvalidFreshOrKept`] naming the field for any spelling
    /// but `fresh` or `kept`: Hylla never guesses which one was meant.
    pub fn declared(raw: &str) -> Result<Self, SettingsError> {
        match raw {
            "fresh" => Ok(FreshOrKept::Fresh),
            "kept" => Ok(FreshOrKept::Kept),
            _ => Err(SettingsError::InvalidFreshOrKept {
                field: AGENTS_FIELD,
                allowed: "fresh or kept",
            }),
        }
    }
}

impl TryFrom<String> for FreshOrKept {
    type Error = SettingsError;

    fn try_from(raw: String) -> Result<Self, Self::Error> {
        Self::declared(&raw)
    }
}

/// The board's switch: what Hylla does with an agent whose work is done, for
/// every agent whose type does not say otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardFreshOrKept {
    /// Fresh or kept.
    pub agents: FreshOrKept,
}

/// The shipped switch, parsed; a malformed seed is a build defect surfaced as
/// a typed error.
///
/// # Errors
/// [`SettingsError::Json`] when the seed does not parse.
pub fn shipped_board_fresh_or_kept() -> Result<BoardFreshOrKept, SettingsError> {
    Ok(serde_json::from_str(SEED_BOARD_FRESH_OR_KEPT)?)
}

impl SettingsDb {
    /// Writes the shipped switch unless it was seeded before, so a user's edit
    /// or removal survives every later open. Returns the count inserted.
    ///
    /// # Errors
    /// A malformed shipped seed, timestamp, or driver failures.
    pub async fn seed_default_board_fresh_or_kept(&self) -> Result<usize, SettingsError> {
        let value = serde_json::to_string(&shipped_board_fresh_or_kept()?)?;
        let now = util::now_rfc3339()?;
        seed_set(
            self.conn(),
            "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO NOTHING",
            vec![SeedRow {
                key: BOARD_FRESH_OR_KEPT_KEY.to_owned(),
                params: vec![
                    crate::db::Value::Text(BOARD_FRESH_OR_KEPT_KEY.to_owned()),
                    crate::db::Value::Text(value),
                    crate::db::Value::Text(now.clone()),
                ],
            }],
            &now,
        )
        .await
    }

    /// The declared switch; `None` when the row is absent.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row that does not read as one,
    /// such as a spelling that is neither fresh nor kept; driver failures
    /// otherwise.
    pub async fn board_fresh_or_kept(&self) -> Result<Option<BoardFreshOrKept>, SettingsError> {
        let Some(entry) = self.setting_get(BOARD_FRESH_OR_KEPT_KEY).await? else {
            return Ok(None);
        };
        serde_json::from_value(entry.value).map(Some).map_err(|e| {
            SettingsError::CorruptRow(format!("settings `{BOARD_FRESH_OR_KEPT_KEY}`: {e}"))
        })
    }

    /// Declares the switch, replacing any earlier declaration.
    ///
    /// # Errors
    /// Serialization, timestamp, or driver failures.
    pub async fn board_fresh_or_kept_set(
        &self,
        declared: &BoardFreshOrKept,
    ) -> Result<(), SettingsError> {
        self.setting_set(BOARD_FRESH_OR_KEPT_KEY, &serde_json::to_value(declared)?)
            .await
    }

    /// Whether an agent of the type `agent_type` names ends once its work is
    /// done. The type's own value wins; a type that follows the board, or an
    /// agent with no type, takes the board's switch.
    ///
    /// # Errors
    /// [`SettingsError::AgentTypeNotFound`] when no type has the id;
    /// [`SettingsError::Undeclared`] when the board's switch is needed and
    /// its row is absent: fresh or kept would be a guess. As
    /// [`Self::board_fresh_or_kept`] and [`Self::agent_type_get`] otherwise.
    pub async fn agent_fresh_or_kept(
        &self,
        agent_type: Option<&str>,
    ) -> Result<FreshOrKept, SettingsError> {
        if let Some(id) = agent_type {
            let row = self
                .agent_type_get(id)
                .await?
                .ok_or_else(|| SettingsError::AgentTypeNotFound { id: id.to_owned() })?;
            match row.declaration.fresh_or_kept {
                AgentTypeFreshOrKept::Fresh => return Ok(FreshOrKept::Fresh),
                AgentTypeFreshOrKept::Kept => return Ok(FreshOrKept::Kept),
                AgentTypeFreshOrKept::FollowBoard => {}
            }
        }
        let board = self
            .board_fresh_or_kept()
            .await?
            .ok_or(SettingsError::Undeclared {
                key: BOARD_FRESH_OR_KEPT_KEY,
                what: "Hylla cannot tell whether an agent whose work is done ends or is kept",
            })?;
        Ok(board.agents)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AgentTypeWrite, WhenCutOff};

    const FRESH: BoardFreshOrKept = BoardFreshOrKept {
        agents: FreshOrKept::Fresh,
    };
    const KEPT: BoardFreshOrKept = BoardFreshOrKept {
        agents: FreshOrKept::Kept,
    };

    /// A complete agent type; `fresh_or_kept` `None` leaves the field out.
    fn agent_type(name: &str, fresh_or_kept: Option<AgentTypeFreshOrKept>) -> AgentTypeWrite {
        AgentTypeWrite {
            name: name.to_owned(),
            constitutions: vec!["shared".to_owned()],
            lagom_limit: "builder".to_owned(),
            profile: String::new(),
            prompt_parts: vec!["role".to_owned()],
            skills: vec!["build".to_owned()],
            naming_rule: "builder-{n}".to_owned(),
            start_folder_rule: "copy the ignored files from main".to_owned(),
            working_folder_rule: "lanes/wt-{name}".to_owned(),
            when_cut_off: Some(WhenCutOff::BringBack),
            fresh_or_kept,
            model: Some(String::new()),
        }
    }

    /// A new store reads fresh once seeded; an edit to kept survives a
    /// reseed; a reset, the shipped value written again, gives fresh.
    #[tokio::test]
    async fn fresh_or_kept_a_new_board_is_fresh_an_edit_survives_a_reseed_and_a_reset_is_fresh() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(db.board_fresh_or_kept().await.expect("read"), None);
        assert_eq!(
            db.seed_default_board_fresh_or_kept().await.expect("seed"),
            1
        );
        assert_eq!(db.board_fresh_or_kept().await.expect("read"), Some(FRESH));

        db.board_fresh_or_kept_set(&KEPT).await.expect("edit");
        assert_eq!(
            db.seed_default_board_fresh_or_kept().await.expect("reseed"),
            0
        );
        assert_eq!(db.board_fresh_or_kept().await.expect("read"), Some(KEPT));

        db.board_fresh_or_kept_set(&shipped_board_fresh_or_kept().expect("shipped"))
            .await
            .expect("reset");
        assert_eq!(db.board_fresh_or_kept().await.expect("read"), Some(FRESH));
    }

    /// A type that leaves the field out stores follow the board, resolves to
    /// the board's value, and follows a later change of the board.
    #[tokio::test]
    async fn fresh_or_kept_a_type_without_its_own_value_follows_the_board() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_board_fresh_or_kept().await.expect("seed");
        let created = db
            .agent_type_upsert(None, &agent_type("plain-type", None))
            .await
            .expect("create");
        assert_eq!(
            created.declaration.fresh_or_kept,
            AgentTypeFreshOrKept::FollowBoard
        );
        assert_eq!(
            db.agent_fresh_or_kept(Some(&created.id))
                .await
                .expect("resolve"),
            FreshOrKept::Fresh
        );
        db.board_fresh_or_kept_set(&KEPT).await.expect("edit");
        assert_eq!(
            db.agent_fresh_or_kept(Some(&created.id))
                .await
                .expect("resolve"),
            FreshOrKept::Kept
        );
        assert_eq!(
            db.agent_fresh_or_kept(None).await.expect("no type"),
            FreshOrKept::Kept
        );
    }

    /// A type's own value wins over the board, either way round.
    #[tokio::test]
    async fn fresh_or_kept_a_types_own_value_wins_over_the_board() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_board_fresh_or_kept().await.expect("seed");
        let kept = db
            .agent_type_upsert(
                None,
                &agent_type("kept-type", Some(AgentTypeFreshOrKept::Kept)),
            )
            .await
            .expect("create kept");
        let fresh = db
            .agent_type_upsert(
                None,
                &agent_type("fresh-type", Some(AgentTypeFreshOrKept::Fresh)),
            )
            .await
            .expect("create fresh");

        assert_eq!(
            db.agent_fresh_or_kept(None).await.expect("board"),
            FreshOrKept::Fresh
        );
        assert_eq!(
            db.agent_fresh_or_kept(Some(&kept.id)).await.expect("kept"),
            FreshOrKept::Kept
        );

        db.board_fresh_or_kept_set(&KEPT).await.expect("edit");
        assert_eq!(
            db.agent_fresh_or_kept(None).await.expect("board"),
            FreshOrKept::Kept
        );
        assert_eq!(
            db.agent_fresh_or_kept(Some(&fresh.id))
                .await
                .expect("fresh"),
            FreshOrKept::Fresh
        );
    }

    /// Any spelling but fresh or kept is refused naming its field, as the
    /// caller's own declaration, and the stored switch stays. A type's value
    /// that is none of its three reads as undeclared, for its surface to
    /// refuse. The accepted spellings are the control.
    #[tokio::test]
    async fn fresh_or_kept_a_bad_spelling_is_refused_with_its_field_and_writes_nothing() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_board_fresh_or_kept().await.expect("seed");
        for bad in ["warm", "Fresh", " kept", "", "follow_board"] {
            let err = FreshOrKept::declared(bad).expect_err("must refuse");
            assert!(
                matches!(
                    &err,
                    SettingsError::InvalidFreshOrKept {
                        field: "agents",
                        ..
                    }
                ),
                "{bad:?}: {err:?}"
            );
            assert!(err.is_declaration_refusal(), "{err:?}");
            assert!(err.to_string().contains("agents"), "{err}");
        }
        assert_eq!(db.board_fresh_or_kept().await.expect("read"), Some(FRESH));
        assert_eq!(
            FreshOrKept::declared("kept").expect("kept"),
            FreshOrKept::Kept
        );
        assert_eq!(
            FreshOrKept::declared("fresh").expect("fresh"),
            FreshOrKept::Fresh
        );

        assert_eq!(AgentTypeFreshOrKept::declared("warm"), None);
        assert_eq!(
            AgentTypeFreshOrKept::declared("follow_board"),
            Some(AgentTypeFreshOrKept::FollowBoard)
        );

        // A stored spelling no write would make is refused on read, never
        // read as either value.
        db.setting_set(
            BOARD_FRESH_OR_KEPT_KEY,
            &serde_json::json!({"agents": "warm"}),
        )
        .await
        .expect("a hand edit");
        let err = db.board_fresh_or_kept().await.expect_err("unreadable");
        let SettingsError::CorruptRow(message) = &err else {
            panic!("a stored bad spelling must read as a corrupt row: {err:?}");
        };
        assert!(message.contains(BOARD_FRESH_OR_KEPT_KEY), "{message}");
        assert!(
            message.contains("agents must be fresh or kept"),
            "{message}"
        );
    }

    /// With the board's row removed, a resolve that needs it is refused and
    /// names the row and its reset; a type with its own value still resolves,
    /// since it never reads the board.
    #[tokio::test]
    async fn fresh_or_kept_without_the_board_row_the_resolve_is_refused_and_names_the_row() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_board_fresh_or_kept().await.expect("seed");
        let follows = db
            .agent_type_upsert(None, &agent_type("plain-type", None))
            .await
            .expect("create");
        let kept = db
            .agent_type_upsert(
                None,
                &agent_type("kept-type", Some(AgentTypeFreshOrKept::Kept)),
            )
            .await
            .expect("create kept");
        assert!(
            db.setting_delete(BOARD_FRESH_OR_KEPT_KEY)
                .await
                .expect("remove"),
            "the seeded row was there to remove"
        );

        for asked in [None, Some(follows.id.as_str())] {
            let err = db.agent_fresh_or_kept(asked).await.expect_err("undeclared");
            let SettingsError::Undeclared { key, .. } = &err else {
                panic!("{asked:?}: a missing switch must be undeclared: {err:?}");
            };
            assert_eq!(*key, BOARD_FRESH_OR_KEPT_KEY);
            assert!(
                err.to_string()
                    .contains("hylla settings reset board.fresh_or_kept"),
                "{err}"
            );
        }
        assert_eq!(
            db.agent_fresh_or_kept(Some(&kept.id))
                .await
                .expect("own value"),
            FreshOrKept::Kept
        );

        let unknown = "00000000-0000-4000-8000-000000000000";
        let err = db
            .agent_fresh_or_kept(Some(unknown))
            .await
            .expect_err("no such type");
        assert!(
            matches!(&err, SettingsError::AgentTypeNotFound { id } if id == unknown),
            "{err:?}"
        );
    }
}
