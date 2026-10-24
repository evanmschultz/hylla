//! When a done card leaves the board for the archive, and when an archived
//! card is deleted, as four declared `settings` rows (DL-703 items 3 and 4).
//!
//! Each row is shipped as seeded, editable data (`seed/board_*.json`), never a
//! compiled number: how long done work stays in view, whether a notice is
//! raised, and whether old archived cards are ever deleted are the user's to
//! declare. A row that is absent is reported as absent, so whatever acts on it
//! refuses rather than guess.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::seed::{SeedRow, seed_set};
use crate::util;
use crate::{SettingsDb, SettingsError};

/// The `settings` key holding [`DoneAutoArchive`].
pub const BOARD_DONE_AUTO_ARCHIVE_DAYS_KEY: &str = "board.done.auto_archive_days";
/// The `settings` key holding [`DoneAutoArchiveNotice`].
pub const BOARD_DONE_AUTO_ARCHIVE_NOTICE_KEY: &str = "board.done.auto_archive_notice";
/// The `settings` key holding [`ArchiveAutoDelete`].
pub const BOARD_ARCHIVE_AUTO_DELETE_DAYS_KEY: &str = "board.archive.auto_delete_days";
/// The `settings` key holding [`ArchiveSizeNotice`].
pub const BOARD_ARCHIVE_SIZE_NOTICE_KEY: &str = "board.archive.size_notice";

const SEED_AUTO_ARCHIVE_DAYS: &str = include_str!("../seed/board_done_auto_archive_days.json");
const SEED_AUTO_ARCHIVE_NOTICE: &str = include_str!("../seed/board_done_auto_archive_notice.json");
const SEED_AUTO_DELETE_DAYS: &str = include_str!("../seed/board_archive_auto_delete_days.json");
const SEED_SIZE_NOTICE: &str = include_str!("../seed/board_archive_size_notice.json");

/// How long a card stays in Done before it moves to the archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DoneAutoArchive {
    /// Whole days in Done. At least one, so a card is seen in Done before it
    /// leaves.
    pub days: u32,
}

/// Whether each automatic archive raises a notice card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DoneAutoArchiveNotice {
    /// `true` raises a notice for every automatic archive.
    pub on: bool,
}

/// How long an archived card is kept before it is deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArchiveAutoDelete {
    /// Whole days in the archive, or never.
    pub days: DeleteAfter,
}

/// Days an archived card is kept, or never deleted. Stored as a number, or the
/// word `"never"`, so the row reads plainly wherever it is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeleteAfter {
    /// Deleted after this many whole days. At least one.
    Days(u32),
    /// Never deleted.
    Never,
}

/// When the archive is large enough to raise a notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArchiveSizeNotice {
    /// Archived cards that raise the notice, or off.
    pub cards: SizeThreshold,
}

/// A count of archived cards, or no notice at all. Stored as a number, or the
/// word `"off"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SizeThreshold {
    /// A notice once the archive holds this many cards. At least one.
    Cards(u32),
    /// No size notice.
    Off,
}

/// The word that stands for [`DeleteAfter::Never`].
const NEVER: &str = "never";
/// The word that stands for [`SizeThreshold::Off`].
const OFF: &str = "off";

/// A whole number, or exactly `word`, read from any format serde reads.
fn count_or_word<'de, D: Deserializer<'de>>(d: D, word: &str) -> Result<Option<u32>, D::Error> {
    use serde::de::Error as _;
    match serde_json::Value::deserialize(d)? {
        serde_json::Value::String(s) if s == word => Ok(None),
        serde_json::Value::Number(n) => n
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .map(Some)
            .ok_or_else(|| {
                D::Error::custom(format!("{n} is not a whole number up to {}", u32::MAX))
            }),
        other => Err(D::Error::custom(format!(
            "expected a whole number or \"{word}\", not {other}"
        ))),
    }
}

impl Serialize for DeleteAfter {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Days(days) => s.serialize_u32(*days),
            Self::Never => s.serialize_str(NEVER),
        }
    }
}

impl<'de> Deserialize<'de> for DeleteAfter {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(count_or_word(d, NEVER)?.map_or(Self::Never, Self::Days))
    }
}

impl Serialize for SizeThreshold {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Cards(cards) => s.serialize_u32(*cards),
            Self::Off => s.serialize_str(OFF),
        }
    }
}

impl<'de> Deserialize<'de> for SizeThreshold {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(count_or_word(d, OFF)?.map_or(Self::Off, Self::Cards))
    }
}

/// One of the four rows, by its key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardArchiveRow {
    /// [`BOARD_DONE_AUTO_ARCHIVE_DAYS_KEY`].
    AutoArchiveDays,
    /// [`BOARD_DONE_AUTO_ARCHIVE_NOTICE_KEY`].
    AutoArchiveNotice,
    /// [`BOARD_ARCHIVE_AUTO_DELETE_DAYS_KEY`].
    AutoDeleteDays,
    /// [`BOARD_ARCHIVE_SIZE_NOTICE_KEY`].
    SizeNotice,
}

impl BoardArchiveRow {
    /// Every row, in the order the Settings window shows them.
    pub const ALL: [Self; 4] = [
        Self::AutoArchiveDays,
        Self::AutoArchiveNotice,
        Self::AutoDeleteDays,
        Self::SizeNotice,
    ];

    /// The row's `settings` key.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::AutoArchiveDays => BOARD_DONE_AUTO_ARCHIVE_DAYS_KEY,
            Self::AutoArchiveNotice => BOARD_DONE_AUTO_ARCHIVE_NOTICE_KEY,
            Self::AutoDeleteDays => BOARD_ARCHIVE_AUTO_DELETE_DAYS_KEY,
            Self::SizeNotice => BOARD_ARCHIVE_SIZE_NOTICE_KEY,
        }
    }

    /// The row keyed `key`, if it is one of the four.
    #[must_use]
    pub fn of(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|row| row.key() == key)
    }

    /// What the row takes, as a refusal tells the person.
    #[must_use]
    pub fn shape(self) -> &'static str {
        match self {
            Self::AutoArchiveDays => "{\"days\": <whole days, 1 or more>}",
            Self::AutoArchiveNotice => "{\"on\": true or false}",
            Self::AutoDeleteDays => "{\"days\": <whole days, 1 or more, or \"never\">}",
            Self::SizeNotice => "{\"cards\": <archived cards, 1 or more, or \"off\">}",
        }
    }
}

/// The four rows as stored; a row that is absent is `None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardArchive {
    /// [`BOARD_DONE_AUTO_ARCHIVE_DAYS_KEY`].
    pub auto_archive_days: Option<DoneAutoArchive>,
    /// [`BOARD_DONE_AUTO_ARCHIVE_NOTICE_KEY`].
    pub auto_archive_notice: Option<DoneAutoArchiveNotice>,
    /// [`BOARD_ARCHIVE_AUTO_DELETE_DAYS_KEY`].
    pub auto_delete_days: Option<ArchiveAutoDelete>,
    /// [`BOARD_ARCHIVE_SIZE_NOTICE_KEY`].
    pub size_notice: Option<ArchiveSizeNotice>,
}

impl BoardArchive {
    /// `row` as stored, as JSON; `None` when it is absent.
    ///
    /// # Errors
    /// [`SettingsError::Json`] if a row does not serialize.
    pub fn row(&self, row: BoardArchiveRow) -> Result<Option<serde_json::Value>, SettingsError> {
        Ok(match row {
            BoardArchiveRow::AutoArchiveDays => self
                .auto_archive_days
                .map(serde_json::to_value)
                .transpose()?,
            BoardArchiveRow::AutoArchiveNotice => self
                .auto_archive_notice
                .map(serde_json::to_value)
                .transpose()?,
            BoardArchiveRow::AutoDeleteDays => self
                .auto_delete_days
                .map(serde_json::to_value)
                .transpose()?,
            BoardArchiveRow::SizeNotice => {
                self.size_notice.map(serde_json::to_value).transpose()?
            }
        })
    }
}

/// `value` read as `row` takes it; anything else is refused naming the row.
fn parse_row<T: serde::de::DeserializeOwned>(
    row: BoardArchiveRow,
    value: serde_json::Value,
) -> Result<T, SettingsError> {
    serde_json::from_value(value).map_err(|e| SettingsError::InvalidBoardArchive {
        key: row.key(),
        reason: format!("{e}; it takes {}", row.shape()),
    })
}

/// A change to some of the four rows; a row left `None` is left as it is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BoardArchiveChange {
    /// [`BOARD_DONE_AUTO_ARCHIVE_DAYS_KEY`].
    pub auto_archive_days: Option<DoneAutoArchive>,
    /// [`BOARD_DONE_AUTO_ARCHIVE_NOTICE_KEY`].
    pub auto_archive_notice: Option<DoneAutoArchiveNotice>,
    /// [`BOARD_ARCHIVE_AUTO_DELETE_DAYS_KEY`].
    pub auto_delete_days: Option<ArchiveAutoDelete>,
    /// [`BOARD_ARCHIVE_SIZE_NOTICE_KEY`].
    pub size_notice: Option<ArchiveSizeNotice>,
}

impl BoardArchiveChange {
    /// A change to `row` alone, read from `value` as that row takes it.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardArchive`] naming the row's key, when
    /// `value` is not the row's shape or holds a value the row refuses.
    pub fn one(row: BoardArchiveRow, value: serde_json::Value) -> Result<Self, SettingsError> {
        let mut change = Self::default();
        match row {
            BoardArchiveRow::AutoArchiveDays => {
                change.auto_archive_days = Some(parse_row(row, value)?);
            }
            BoardArchiveRow::AutoArchiveNotice => {
                change.auto_archive_notice = Some(parse_row(row, value)?);
            }
            BoardArchiveRow::AutoDeleteDays => {
                change.auto_delete_days = Some(parse_row(row, value)?);
            }
            BoardArchiveRow::SizeNotice => {
                change.size_notice = Some(parse_row(row, value)?);
            }
        }
        change.check()?;
        Ok(change)
    }

    /// Refuses a value no automatic archive or cleanup could honour.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardArchive`] naming the row's key.
    pub fn check(&self) -> Result<(), SettingsError> {
        let refuse = |row: BoardArchiveRow, why: &str| {
            Err(SettingsError::InvalidBoardArchive {
                key: row.key(),
                reason: format!("{why}; it takes {}", row.shape()),
            })
        };
        if self.auto_archive_days.is_some_and(|r| r.days == 0) {
            return refuse(
                BoardArchiveRow::AutoArchiveDays,
                "days is 0, so a card would leave Done the moment it lands there",
            );
        }
        if self
            .auto_delete_days
            .is_some_and(|r| r.days == DeleteAfter::Days(0))
        {
            return refuse(
                BoardArchiveRow::AutoDeleteDays,
                "days is 0, so a card would be deleted the moment it is archived",
            );
        }
        if self
            .size_notice
            .is_some_and(|r| r.cards == SizeThreshold::Cards(0))
        {
            return refuse(
                BoardArchiveRow::SizeNotice,
                "cards is 0, so the notice would be raised with nothing archived",
            );
        }
        Ok(())
    }

    /// Each row this change names, with its value as stored.
    fn rows(&self) -> Result<Vec<(String, serde_json::Value)>, SettingsError> {
        let as_read = self.as_read();
        let mut rows = Vec::new();
        for row in BoardArchiveRow::ALL {
            if let Some(value) = as_read.row(row)? {
                rows.push((row.key().to_owned(), value));
            }
        }
        Ok(rows)
    }
}

/// Every row's shipped seed, as its row.
fn shipped_rows() -> [(BoardArchiveRow, &'static str); 4] {
    [
        (BoardArchiveRow::AutoArchiveDays, SEED_AUTO_ARCHIVE_DAYS),
        (BoardArchiveRow::AutoArchiveNotice, SEED_AUTO_ARCHIVE_NOTICE),
        (BoardArchiveRow::AutoDeleteDays, SEED_AUTO_DELETE_DAYS),
        (BoardArchiveRow::SizeNotice, SEED_SIZE_NOTICE),
    ]
}

/// The shipped rows, parsed and checked; a malformed seed is a build defect
/// surfaced as a typed error.
///
/// # Errors
/// [`SettingsError::InvalidBoardArchive`] when a seed does not parse or would
/// be refused.
pub fn shipped_board_archive() -> Result<BoardArchive, SettingsError> {
    let mut shipped = BoardArchiveChange::default();
    for (row, seed) in shipped_rows() {
        let value: serde_json::Value =
            serde_json::from_str(seed).map_err(|e| SettingsError::InvalidBoardArchive {
                key: row.key(),
                reason: format!("the shipped seed is not JSON: {e}"),
            })?;
        shipped.merge(BoardArchiveChange::one(row, value)?);
    }
    Ok(shipped.as_read())
}

impl BoardArchiveChange {
    /// Takes every row `other` names over this one's.
    fn merge(&mut self, other: Self) {
        self.auto_archive_days = other.auto_archive_days.or(self.auto_archive_days);
        self.auto_archive_notice = other.auto_archive_notice.or(self.auto_archive_notice);
        self.auto_delete_days = other.auto_delete_days.or(self.auto_delete_days);
        self.size_notice = other.size_notice.or(self.size_notice);
    }

    /// The rows this names, as a read of them answers; a row it leaves out
    /// reads as absent.
    fn as_read(self) -> BoardArchive {
        BoardArchive {
            auto_archive_days: self.auto_archive_days,
            auto_archive_notice: self.auto_archive_notice,
            auto_delete_days: self.auto_delete_days,
            size_notice: self.size_notice,
        }
    }
}

impl SettingsDb {
    /// Writes each shipped row unless it was seeded before, so a user's edit
    /// or removal survives every later open. Returns the count inserted.
    ///
    /// # Errors
    /// A malformed shipped seed, timestamp, or driver failures.
    pub async fn seed_default_board_archive(&self) -> Result<usize, SettingsError> {
        let shipped = shipped_board_archive()?;
        let now = util::now_rfc3339()?;
        let mut rows = Vec::new();
        for row in BoardArchiveRow::ALL {
            let Some(value) = shipped.row(row)? else {
                continue;
            };
            rows.push(SeedRow {
                key: row.key().to_owned(),
                params: vec![
                    crate::db::Value::Text(row.key().to_owned()),
                    crate::db::Value::Text(serde_json::to_string(&value)?),
                    crate::db::Value::Text(now.clone()),
                ],
            });
        }
        seed_set(
            self.conn(),
            "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO NOTHING",
            rows,
            &now,
        )
        .await
    }

    /// The four rows as declared; each absent row is `None`.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] naming the key of a row that does not
    /// parse or that its check refuses; driver failures otherwise.
    pub async fn board_archive(&self) -> Result<BoardArchive, SettingsError> {
        let mut declared = BoardArchiveChange::default();
        for row in BoardArchiveRow::ALL {
            let Some(entry) = self.setting_get(row.key()).await? else {
                continue;
            };
            let read = BoardArchiveChange::one(row, entry.value)
                .map_err(|e| SettingsError::CorruptRow(format!("settings `{}`: {e}", row.key())))?;
            declared.merge(read);
        }
        Ok(declared.as_read())
    }

    /// Writes every row `change` names in one transaction, after checking all
    /// of them: a refused row writes nothing, not even the rows beside it.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardArchive`], serialization, timestamp, or
    /// driver failures.
    pub async fn board_archive_set(
        &self,
        change: &BoardArchiveChange,
    ) -> Result<(), SettingsError> {
        change.check()?;
        let rows = change.rows()?;
        if rows.is_empty() {
            return Ok(());
        }
        self.setting_set_all(&rows).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_absent() -> BoardArchive {
        BoardArchive {
            auto_archive_days: None,
            auto_archive_notice: None,
            auto_delete_days: None,
            size_notice: None,
        }
    }

    /// The shipped values are the declared defaults: seven days in Done, no
    /// notice, deleted after thirty days, no size notice.
    #[test]
    fn the_shipped_rows_are_the_declared_defaults() {
        assert_eq!(
            shipped_board_archive().expect("shipped"),
            BoardArchive {
                auto_archive_days: Some(DoneAutoArchive { days: 7 }),
                auto_archive_notice: Some(DoneAutoArchiveNotice { on: false }),
                auto_delete_days: Some(ArchiveAutoDelete {
                    days: DeleteAfter::Days(30)
                }),
                size_notice: Some(ArchiveSizeNotice {
                    cards: SizeThreshold::Off
                }),
            }
        );
    }

    /// Every row lands once, on real SQLite, and a user's edit survives a
    /// reseed; a row removed by hand reads as absent, never as a default.
    #[tokio::test]
    async fn each_row_is_seeded_once_and_an_edit_survives_a_reseed() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(db.board_archive().await.expect("read"), all_absent());
        assert_eq!(db.seed_default_board_archive().await.expect("seed"), 4);
        assert_eq!(
            db.board_archive().await.expect("read"),
            shipped_board_archive().expect("shipped")
        );
        let edit = BoardArchiveChange {
            auto_archive_days: Some(DoneAutoArchive { days: 1 }),
            auto_archive_notice: Some(DoneAutoArchiveNotice { on: true }),
            auto_delete_days: Some(ArchiveAutoDelete {
                days: DeleteAfter::Never,
            }),
            size_notice: Some(ArchiveSizeNotice {
                cards: SizeThreshold::Cards(500),
            }),
        };
        db.board_archive_set(&edit).await.expect("edit");
        assert_eq!(db.seed_default_board_archive().await.expect("reseed"), 0);
        let edited = BoardArchive {
            auto_archive_days: edit.auto_archive_days,
            auto_archive_notice: edit.auto_archive_notice,
            auto_delete_days: edit.auto_delete_days,
            size_notice: edit.size_notice,
        };
        assert_eq!(db.board_archive().await.expect("read"), edited);
        db.setting_delete(BOARD_ARCHIVE_SIZE_NOTICE_KEY)
            .await
            .expect("remove one row");
        assert_eq!(
            db.board_archive().await.expect("read").size_notice,
            None,
            "a removed row is absent"
        );
    }

    /// A change names only the rows it changes; the rest keep what they hold.
    #[tokio::test]
    async fn a_change_to_one_row_leaves_the_others_as_they_are() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_board_archive().await.expect("seed");
        db.board_archive_set(&BoardArchiveChange {
            auto_delete_days: Some(ArchiveAutoDelete {
                days: DeleteAfter::Days(90),
            }),
            ..BoardArchiveChange::default()
        })
        .await
        .expect("one row");
        let shipped = shipped_board_archive().expect("shipped");
        assert_eq!(
            db.board_archive().await.expect("read"),
            BoardArchive {
                auto_delete_days: Some(ArchiveAutoDelete {
                    days: DeleteAfter::Days(90)
                }),
                ..shipped
            }
        );
    }

    /// Zero days or zero cards is refused naming the row's key, and nothing
    /// in the change is written, not even a valid row beside it.
    #[tokio::test]
    async fn a_zero_is_refused_naming_its_key_and_writes_nothing() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_board_archive().await.expect("seed");
        let before = db.board_archive().await.expect("read");
        let valid_beside = Some(DoneAutoArchiveNotice { on: true });
        for (change, key) in [
            (
                BoardArchiveChange {
                    auto_archive_days: Some(DoneAutoArchive { days: 0 }),
                    auto_archive_notice: valid_beside,
                    ..BoardArchiveChange::default()
                },
                BOARD_DONE_AUTO_ARCHIVE_DAYS_KEY,
            ),
            (
                BoardArchiveChange {
                    auto_delete_days: Some(ArchiveAutoDelete {
                        days: DeleteAfter::Days(0),
                    }),
                    auto_archive_notice: valid_beside,
                    ..BoardArchiveChange::default()
                },
                BOARD_ARCHIVE_AUTO_DELETE_DAYS_KEY,
            ),
            (
                BoardArchiveChange {
                    size_notice: Some(ArchiveSizeNotice {
                        cards: SizeThreshold::Cards(0),
                    }),
                    auto_archive_notice: valid_beside,
                    ..BoardArchiveChange::default()
                },
                BOARD_ARCHIVE_SIZE_NOTICE_KEY,
            ),
        ] {
            let e = db.board_archive_set(&change).await.expect_err("zero");
            assert!(
                matches!(&e, SettingsError::InvalidBoardArchive { key: k, .. } if *k == key),
                "{e:?}"
            );
            assert!(e.to_string().contains(key), "{e}");
            assert!(e.is_declaration_refusal(), "the caller's to fix");
            assert_eq!(db.board_archive().await.expect("read"), before);
        }
    }

    /// The parse boundary: each row reads its own shape, and anything else is
    /// refused naming the row's key and the shape it takes.
    #[test]
    fn each_row_parses_its_shape_and_refuses_anything_else_naming_its_key() {
        use serde_json::json;
        let one = |row, value| BoardArchiveChange::one(row, value);
        assert_eq!(
            one(BoardArchiveRow::AutoDeleteDays, json!({"days": "never"})).expect("never"),
            BoardArchiveChange {
                auto_delete_days: Some(ArchiveAutoDelete {
                    days: DeleteAfter::Never
                }),
                ..BoardArchiveChange::default()
            }
        );
        assert_eq!(
            one(BoardArchiveRow::SizeNotice, json!({"cards": 500})).expect("500"),
            BoardArchiveChange {
                size_notice: Some(ArchiveSizeNotice {
                    cards: SizeThreshold::Cards(500)
                }),
                ..BoardArchiveChange::default()
            }
        );
        assert_eq!(
            one(BoardArchiveRow::AutoArchiveDays, json!({"days": 3})).expect("3"),
            BoardArchiveChange {
                auto_archive_days: Some(DoneAutoArchive { days: 3 }),
                ..BoardArchiveChange::default()
            }
        );
        assert_eq!(
            one(BoardArchiveRow::AutoArchiveNotice, json!({"on": true})).expect("on"),
            BoardArchiveChange {
                auto_archive_notice: Some(DoneAutoArchiveNotice { on: true }),
                ..BoardArchiveChange::default()
            }
        );
        for (row, bad) in [
            (BoardArchiveRow::AutoArchiveDays, json!({"days": 0})),
            (BoardArchiveRow::AutoArchiveDays, json!({"days": -1})),
            (BoardArchiveRow::AutoArchiveDays, json!({"days": "never"})),
            (BoardArchiveRow::AutoArchiveDays, json!({})),
            (BoardArchiveRow::AutoArchiveNotice, json!({"on": "yes"})),
            (
                BoardArchiveRow::AutoArchiveNotice,
                json!({"on": true, "column": "done"}),
            ),
            (BoardArchiveRow::AutoDeleteDays, json!({"days": "forever"})),
            (BoardArchiveRow::AutoDeleteDays, json!({"days": null})),
            (BoardArchiveRow::AutoDeleteDays, json!({"days": 0})),
            (BoardArchiveRow::SizeNotice, json!({"cards": "never"})),
            (BoardArchiveRow::SizeNotice, json!({"cards": 1.5})),
            (BoardArchiveRow::SizeNotice, json!({"cards": 0})),
            (BoardArchiveRow::SizeNotice, json!(500)),
        ] {
            let e = one(row, bad.clone()).expect_err(&format!("{bad} for {}", row.key()));
            assert!(
                matches!(&e, SettingsError::InvalidBoardArchive { key, .. } if *key == row.key()),
                "{bad}: {e:?}"
            );
            assert!(e.to_string().contains(row.key()), "{e}");
            assert!(e.is_declaration_refusal(), "{e}");
        }
    }

    /// A stored row Hylla cannot read is reported naming its key, never read
    /// as absent or as a default.
    #[tokio::test]
    async fn a_corrupt_stored_row_is_refused_naming_its_key() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_board_archive().await.expect("seed");
        for row in BoardArchiveRow::ALL {
            let db = SettingsDb::open_in_memory().await.expect("open");
            db.seed_default_board_archive().await.expect("seed");
            db.setting_set(row.key(), &serde_json::json!({"days": 0, "cards": 0}))
                .await
                .expect("a row written past every check");
            let e = db.board_archive().await.expect_err("corrupt");
            assert!(
                matches!(&e, SettingsError::CorruptRow(m) if m.contains(row.key())),
                "{e:?}"
            );
        }
    }

    /// Each row reads back as the JSON it is stored as, and the CLI's names
    /// for the rows are their keys.
    #[test]
    fn each_row_reads_back_as_stored_by_its_key() {
        let shipped = shipped_board_archive().expect("shipped");
        let read = |row| shipped.row(row).expect("serializes");
        assert_eq!(
            read(BoardArchiveRow::AutoArchiveDays),
            Some(serde_json::json!({"days": 7}))
        );
        assert_eq!(
            read(BoardArchiveRow::AutoArchiveNotice),
            Some(serde_json::json!({"on": false}))
        );
        assert_eq!(
            read(BoardArchiveRow::AutoDeleteDays),
            Some(serde_json::json!({"days": 30}))
        );
        assert_eq!(
            read(BoardArchiveRow::SizeNotice),
            Some(serde_json::json!({"cards": "off"}))
        );
        for row in BoardArchiveRow::ALL {
            assert_eq!(BoardArchiveRow::of(row.key()), Some(row));
        }
        assert_eq!(BoardArchiveRow::of("board.archive"), None);
    }
}
