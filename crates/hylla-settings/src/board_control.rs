//! The board's own declarations: its columns, the colours it offers, the kinds
//! a card may be, the labels a thread entry may carry, and whether the
//! Archived lane shows (DL-452, DL-531 items 2-3, DL-568, DL-574 items 1 and
//! 3, DL-582 item 2).
//!
//! Every one is the user's: seeded rows, any of them changed or removed, none
//! named in code. A change is refused before anything is written when it names
//! something the board does not declare, and the refusal lists what it does
//! declare in the user's own words.
//!
//! Which cards sit in a column lives in `work.db`, which this crate cannot
//! see, so refusing to remove a column that still holds cards is the caller's;
//! this layer refuses only what it can see, a column a workflow event names.

use serde::{Deserialize, Serialize};

use crate::db::{Query, Row, TransactionBehavior};
use crate::retry::{begin_with_lock_retry, commit_with_lock_retry};
use crate::util;
use crate::vocab::row_to_column_decl;
use crate::{BoardColumnDecl, SealDriverError, SettingsDb, SettingsError};

/// Applied defaults and unavailable colour declarations retained for host warnings.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct BoardColumnColourSeedReport {
    /// Columns assigned their shipped colour.
    pub updated: usize,
    /// Column names and validation failures for defaults not applied.
    pub skipped: Vec<(String, String)>,
}

impl SettingsDb {
    /// Fills only never-seeded, uncoloured columns; later edits and removals stay put.
    ///
    /// # Errors
    /// Malformed shipped data, timestamp or database failures.
    pub async fn seed_default_board_column_colours(
        &self,
    ) -> Result<BoardColumnColourSeedReport, SettingsError> {
        let colours: std::collections::BTreeMap<String, String> =
            serde_json::from_str(include_str!("../seed/board_column_colours.json"))?;
        for (name, colour) in &colours {
            checked_name("column", name)?;
            checked_name("colour", colour)?;
        }
        let now = util::now_rfc3339()?;
        self.conn().with_conn(move |conn| {
            let tx = crate::migrate::begin_migration_tx(conn)?;
            let mut report = BoardColumnColourSeedReport::default();
            let mut rows = Vec::new();
            for (name, colour) in colours {
                if crate::seed::seed_record(&tx, "board_column_colours", &name)?.is_some() {
                    continue;
                }
                match column_on(&tx, &name) {
                    Ok(column) if column.colour.is_none() => {}
                    Ok(_) | Err(SettingsError::UnknownBoardDeclaration { .. }) => {
                        crate::seed::insert_record(&tx, "board_column_colours", &name, None, &now)?;
                        continue;
                    }
                    Err(error) => return Err(error),
                }
                match offered_colour(&tx, Some(&colour)) {
                    Ok(()) => {}
                    Err(error @ SettingsError::UnknownBoardDeclaration { .. }) => {
                        report.skipped.push((name, error.to_string()));
                        continue;
                    }
                    Err(error) => return Err(error),
                }
                rows.push(crate::seed::SeedRow {
                    key: name.clone(),
                    params: vec![crate::db::Value::Text(name), crate::db::Value::Text(colour)],
                });
            }
            report.updated = crate::seed::seed_rows(
                &tx, "board_column_colours",
                "UPDATE workflow_board_columns SET colour = ?2 WHERE name = ?1 AND colour IS NULL",
                rows, &now,
            )?;
            crate::migrate::commit_migration_tx(tx)?;
            Ok(report)
        }).await
    }
}

/// The `settings` key holding [`ArchivedLane`].
pub const BOARD_ARCHIVED_LANE_KEY: &str = "board.archived_lane";

/// The entry label an escalation carries when its writer gives none: the
/// seeded row's name. Its words are the user's, edited like any label's.
pub const ESCALATION_ENTRY_LABEL: &str = "escalation";

/// Whether the board shows the Archived lane, last after every column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArchivedLane {
    /// `true` shows archived cards in their own lane, each with Restore.
    pub shown: bool,
}

/// The lane as shipped: hidden until the person shows it (DL-574 item 1). No
/// row is seeded; a file holding none reads as this.
const SHIPPED_ARCHIVED_LANE: ArchivedLane = ArchivedLane { shown: false };

/// The `settings` key holding [`SubCards`].
pub const BOARD_SUB_CARDS_KEY: &str = "board.sub_cards";

/// How the board shows a card that is under another card (DL-665 items 1-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubCards {
    /// `true` shows each sub-card as its own card in its column, with a chip
    /// naming its parent; `false` shows sub-cards inside their parent.
    pub separate: bool,
}

/// Sub-cards as shipped: inside their parent until the person switches the
/// separate view on (DL-665 item 2). No row is seeded; a file holding none
/// reads as this.
const SHIPPED_SUB_CARDS: SubCards = SubCards { separate: false };

/// One colour the board offers. The name is what the theme draws; the board
/// never stores a colour value of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardColourDecl {
    /// The colour's name, as the theme knows it.
    pub name: String,
    /// Display order, ascending.
    pub position: i64,
    /// Row identity, minted by the store.
    pub uuid: String,
}

/// One declared card kind or entry label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardTagDecl {
    /// The id a card or an entry stores.
    pub name: String,
    /// The words shown for it; `None` shows the name.
    pub label: Option<String>,
    /// One of the board's colours; `None` for none.
    pub colour: Option<String>,
    /// Display order, ascending.
    pub position: i64,
    /// Row identity, minted by the store.
    pub uuid: String,
}

/// Which tag registry a call reads or changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardTags {
    /// The kinds a card may be (DL-452 item 3).
    CardKinds,
    /// The labels a thread entry may carry (DL-582 item 2).
    EntryLabels,
}

impl BoardTags {
    fn table(self) -> &'static str {
        match self {
            Self::CardKinds => "board_card_kinds",
            Self::EntryLabels => "board_entry_labels",
        }
    }

    /// What a refusal calls one of these.
    #[must_use]
    pub fn what(self) -> &'static str {
        match self {
            Self::CardKinds => "card kind",
            Self::EntryLabels => "entry label",
        }
    }
}

/// Refuses a name a reader could not tell from another, or that hides in a
/// rendering: blank, padded, or holding a control character.
pub(crate) fn checked_name(what: &'static str, name: &str) -> Result<(), SettingsError> {
    let reason = if name.trim().is_empty() {
        Some("it is blank")
    } else if name.trim() != name {
        Some("it has leading or trailing whitespace")
    } else if name.chars().any(char::is_control) {
        Some("it holds a control character")
    } else {
        None
    };
    match reason {
        Some(reason) => Err(SettingsError::InvalidBoardDeclaration {
            what,
            name: name.to_owned(),
            reason: reason.to_owned(),
        }),
        None => Ok(()),
    }
}

/// Refuses words that would show as nothing or break the line they sit on.
pub(crate) fn checked_label(
    what: &'static str,
    name: &str,
    label: Option<&str>,
) -> Result<(), SettingsError> {
    let Some(label) = label else {
        return Ok(());
    };
    let reason = if label.trim().is_empty() {
        Some("its words are blank; give none to show the name")
    } else if label.chars().any(char::is_control) {
        Some("its words hold a control character")
    } else {
        None
    };
    match reason {
        Some(reason) => Err(SettingsError::InvalidBoardDeclaration {
            what,
            name: name.to_owned(),
            reason: reason.to_owned(),
        }),
        None => Ok(()),
    }
}

fn row_to_colour(row: &Row) -> Result<BoardColourDecl, SettingsError> {
    Ok(BoardColourDecl {
        name: row.get(0).seal()?,
        position: row.get(1).seal()?,
        uuid: row.get(2).seal()?,
    })
}

fn row_to_tag(row: &Row) -> Result<BoardTagDecl, SettingsError> {
    Ok(BoardTagDecl {
        name: row.get(0).seal()?,
        label: row.get::<Option<String>>(1).seal()?,
        colour: row.get::<Option<String>>(2).seal()?,
        position: row.get(3).seal()?,
        uuid: row.get(4).seal()?,
    })
}

const COLUMN_SELECT: &str = "SELECT name, position, needs_human, uuid, label, hidden, private, colour \
     FROM workflow_board_columns";

/// Every declared column, in display order, read inside a turn.
fn columns_on(conn: &rusqlite::Connection) -> Result<Vec<BoardColumnDecl>, SettingsError> {
    conn.query(&format!("{COLUMN_SELECT} ORDER BY position, name"), ())
        .seal()?
        .map(|row| row_to_column_decl(&row))
        .collect()
}

/// The column `name`, or the refusal naming every declared column by the
/// words the board shows for it.
fn column_on(conn: &rusqlite::Connection, name: &str) -> Result<BoardColumnDecl, SettingsError> {
    let columns = columns_on(conn)?;
    match columns.iter().find(|c| c.name == name) {
        Some(found) => Ok(found.clone()),
        None => Err(SettingsError::UnknownBoardDeclaration {
            what: "column",
            name: name.to_owned(),
            declared: columns.iter().map(shown_column).collect(),
        }),
    }
}

/// A column as a refusal names it: its id, and its words when they differ.
#[must_use]
pub fn shown_column(column: &BoardColumnDecl) -> String {
    match &column.label {
        Some(label) if *label != column.name => format!("{label} ({})", column.name),
        _ => column.name.clone(),
    }
}

/// Refuses a colour the board does not offer, naming those it does.
pub(crate) fn offered_colour(
    conn: &rusqlite::Connection,
    colour: Option<&str>,
) -> Result<(), SettingsError> {
    let Some(colour) = colour else {
        return Ok(());
    };
    let offered: Vec<String> = conn
        .query("SELECT name FROM board_colours ORDER BY position, name", ())
        .seal()?
        .map(|row| row.get::<String>(0).seal())
        .collect::<Result<_, _>>()?;
    if offered.iter().any(|c| c == colour) {
        Ok(())
    } else {
        Err(SettingsError::UnknownBoardDeclaration {
            what: "colour",
            name: colour.to_owned(),
            declared: offered,
        })
    }
}

/// One past the highest position in `table`, so a new row lands last.
fn next_position(conn: &rusqlite::Connection, table: &str) -> Result<i64, SettingsError> {
    let mut rows = conn
        .query(
            &format!("SELECT COALESCE(MAX(position), -1) + 1 FROM {table}"),
            (),
        )
        .seal()?;
    let row = rows.next().ok_or_else(|| {
        SettingsError::CorruptRow(format!("MAX(position) over {table} gave no row"))
    })?;
    row.get(0).seal()
}

impl SettingsDb {
    /// Runs `change` in one `IMMEDIATE` transaction and commits it, so a
    /// check and the write it guards see the same rows.
    pub(crate) async fn board_change<T, F>(&self, change: F) -> Result<T, SettingsError>
    where
        F: FnOnce(&rusqlite::Connection) -> Result<T, SettingsError> + Send + 'static,
        T: Send + 'static,
    {
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                let answer = change(&tx)?;
                commit_with_lock_retry(tx)?;
                Ok(answer)
            })
            .await
    }

    /// Adds a column after every other, showing `label` or, with none, its
    /// name.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardDeclaration`] for a name a reader could not
    /// tell apart, blank words, or a name already declared; storage failure.
    pub async fn board_column_add(
        &self,
        name: &str,
        label: Option<&str>,
    ) -> Result<BoardColumnDecl, SettingsError> {
        checked_name("column", name)?;
        checked_label("column", name, label)?;
        let (name, label) = (name.to_owned(), label.map(str::to_owned));
        self.board_change(move |conn| {
            if columns_on(conn)?.iter().any(|c| c.name == name) {
                return Err(SettingsError::InvalidBoardDeclaration {
                    what: "column",
                    name,
                    reason: "a column of that name is already declared".to_owned(),
                });
            }
            let position = next_position(conn, "workflow_board_columns")?;
            conn.run(
                "INSERT INTO workflow_board_columns (name, position, label) VALUES (?1, ?2, ?3)",
                (name.as_str(), position, label),
            )
            .seal()?;
            column_on(conn, &name)
        })
        .await
    }

    /// Changes the words the board shows for column `name`; `None` shows the
    /// name. The name itself is the id cards and events store, so it stays.
    ///
    /// # Errors
    /// [`SettingsError::UnknownBoardDeclaration`] for an undeclared column,
    /// [`SettingsError::InvalidBoardDeclaration`] for blank words; storage
    /// failure.
    pub async fn board_column_rename(
        &self,
        name: &str,
        label: Option<&str>,
    ) -> Result<BoardColumnDecl, SettingsError> {
        checked_label("column", name, label)?;
        let (name, label) = (name.to_owned(), label.map(str::to_owned));
        self.board_change(move |conn| {
            column_on(conn, &name)?;
            conn.run(
                "UPDATE workflow_board_columns SET label = ?2 WHERE name = ?1",
                (name.as_str(), label),
            )
            .seal()?;
            column_on(conn, &name)
        })
        .await
    }

    /// Puts the columns in the order `names` gives, which must name every
    /// declared column exactly once.
    ///
    /// # Errors
    /// [`SettingsError::UnknownBoardDeclaration`] for a name the board does not
    /// declare, [`SettingsError::InvalidBoardDeclaration`] for a name given
    /// twice or a column left out; storage failure.
    pub async fn board_column_reorder(
        &self,
        names: &[String],
    ) -> Result<Vec<BoardColumnDecl>, SettingsError> {
        let names = names.to_vec();
        self.board_change(move |conn| {
            let columns = columns_on(conn)?;
            for (i, name) in names.iter().enumerate() {
                if !columns.iter().any(|c| c.name == *name) {
                    return Err(SettingsError::UnknownBoardDeclaration {
                        what: "column",
                        name: name.clone(),
                        declared: columns.iter().map(shown_column).collect(),
                    });
                }
                if names[..i].contains(name) {
                    return Err(SettingsError::InvalidBoardDeclaration {
                        what: "column",
                        name: name.clone(),
                        reason: "it is listed twice in the new order".to_owned(),
                    });
                }
            }
            if let Some(left_out) = columns.iter().find(|c| !names.contains(&c.name)) {
                return Err(SettingsError::InvalidBoardDeclaration {
                    what: "column",
                    name: left_out.name.clone(),
                    reason: "the new order leaves it out; give every column once".to_owned(),
                });
            }
            for (position, name) in names.iter().enumerate() {
                let position = i64::try_from(position).map_err(|e| {
                    SettingsError::CorruptRow(format!("column position {position}: {e}"))
                })?;
                conn.run(
                    "UPDATE workflow_board_columns SET position = ?2 WHERE name = ?1",
                    (name.as_str(), position),
                )
                .seal()?;
            }
            columns_on(conn)
        })
        .await
    }

    /// Hides column `name` from the board, or shows it again.
    ///
    /// # Errors
    /// [`SettingsError::UnknownBoardDeclaration`] for an undeclared column;
    /// storage failure.
    pub async fn board_column_set_hidden(
        &self,
        name: &str,
        hidden: bool,
    ) -> Result<BoardColumnDecl, SettingsError> {
        self.board_column_set_flag(name, "hidden", hidden).await
    }

    /// Makes column `name` the person's alone, or open to agents again.
    ///
    /// # Errors
    /// As [`board_column_set_hidden`](Self::board_column_set_hidden).
    pub async fn board_column_set_private(
        &self,
        name: &str,
        private: bool,
    ) -> Result<BoardColumnDecl, SettingsError> {
        self.board_column_set_flag(name, "private", private).await
    }

    async fn board_column_set_flag(
        &self,
        name: &str,
        flag: &'static str,
        on: bool,
    ) -> Result<BoardColumnDecl, SettingsError> {
        let name = name.to_owned();
        self.board_change(move |conn| {
            column_on(conn, &name)?;
            conn.run(
                &format!("UPDATE workflow_board_columns SET {flag} = ?2 WHERE name = ?1"),
                (name.as_str(), on),
            )
            .seal()?;
            column_on(conn, &name)
        })
        .await
    }

    /// Gives column `name` one of the board's colours, or none.
    ///
    /// # Errors
    /// [`SettingsError::UnknownBoardDeclaration`] for an undeclared column or
    /// a colour the board does not offer; storage failure.
    pub async fn board_column_set_colour(
        &self,
        name: &str,
        colour: Option<&str>,
    ) -> Result<BoardColumnDecl, SettingsError> {
        let (name, colour) = (name.to_owned(), colour.map(str::to_owned));
        self.board_change(move |conn| {
            column_on(conn, &name)?;
            offered_colour(conn, colour.as_deref())?;
            conn.run(
                "UPDATE workflow_board_columns SET colour = ?2 WHERE name = ?1",
                (name.as_str(), colour),
            )
            .seal()?;
            column_on(conn, &name)
        })
        .await
    }

    /// Removes column `name` and returns it as it was. Whether any card still
    /// sits in it is the caller's to check; this refuses a column a workflow
    /// event moves steps to, naming the events.
    ///
    /// # Errors
    /// [`SettingsError::UnknownBoardDeclaration`] for an undeclared column,
    /// [`SettingsError::BoardDeclarationInUse`] naming the events; storage
    /// failure.
    pub async fn board_column_remove(&self, name: &str) -> Result<BoardColumnDecl, SettingsError> {
        let name = name.to_owned();
        self.board_change(move |conn| {
            let removed = column_on(conn, &name)?;
            let events: Vec<String> = conn
                .query(
                    "SELECT name FROM workflow_event_names WHERE board_column = ?1 ORDER BY name",
                    [name.as_str()],
                )
                .seal()?
                .map(|row| row.get::<String>(0).seal())
                .collect::<Result<_, _>>()?;
            if !events.is_empty() {
                return Err(SettingsError::BoardDeclarationInUse {
                    what: "column",
                    name,
                    used_by: events
                        .into_iter()
                        .map(|e| format!("the workflow event {e:?}"))
                        .collect(),
                });
            }
            conn.run(
                "DELETE FROM workflow_board_columns WHERE name = ?1",
                [name.as_str()],
            )
            .seal()?;
            Ok(removed)
        })
        .await
    }

    /// The colours the board offers, in display order.
    ///
    /// # Errors
    /// Storage failure.
    pub async fn board_colours(&self) -> Result<Vec<BoardColourDecl>, SettingsError> {
        Ok(util::list_drained(
            self.conn(),
            "SELECT name, position, uuid FROM board_colours ORDER BY position, name",
            None,
            row_to_colour,
        )
        .await?
        .items)
    }

    /// Offers one more colour, after every other.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardDeclaration`] for a name a reader could not
    /// tell apart or one already offered; storage failure.
    pub async fn board_colour_add(&self, name: &str) -> Result<BoardColourDecl, SettingsError> {
        checked_name("colour", name)?;
        let name = name.to_owned();
        self.board_change(move |conn| {
            let taken = conn
                .query(
                    "SELECT name FROM board_colours WHERE name = ?1",
                    [name.as_str()],
                )
                .seal()?
                .len();
            if taken > 0 {
                return Err(SettingsError::InvalidBoardDeclaration {
                    what: "colour",
                    name,
                    reason: "the board already offers it".to_owned(),
                });
            }
            let position = next_position(conn, "board_colours")?;
            conn.run(
                "INSERT INTO board_colours (name, position) VALUES (?1, ?2)",
                (name.as_str(), position),
            )
            .seal()?;
            conn.query(
                "SELECT name, position, uuid FROM board_colours WHERE name = ?1",
                [name.as_str()],
            )
            .seal()?
            .next()
            .map(|row| row_to_colour(&row))
            .ok_or_else(|| SettingsError::CorruptRow(format!("colour {name:?} not read back")))?
        })
        .await
    }

    /// Stops offering colour `name`. A colour a column, a card kind or an entry
    /// label still uses is refused, naming each; a card that carries it keeps
    /// it, and the board shows that card with no colour.
    ///
    /// # Errors
    /// [`SettingsError::UnknownBoardDeclaration`] for a colour not offered,
    /// [`SettingsError::BoardDeclarationInUse`] naming its users; storage
    /// failure.
    pub async fn board_colour_remove(&self, name: &str) -> Result<(), SettingsError> {
        let name = name.to_owned();
        self.board_change(move |conn| {
            offered_colour(conn, Some(&name))?;
            let mut used_by = Vec::new();
            for (table, what) in [
                ("workflow_board_columns", "column"),
                ("board_card_kinds", "card kind"),
                ("board_entry_labels", "entry label"),
            ] {
                for row in conn
                    .query(
                        &format!("SELECT name FROM {table} WHERE colour = ?1 ORDER BY name"),
                        [name.as_str()],
                    )
                    .seal()?
                {
                    let user: String = row.get(0).seal()?;
                    used_by.push(format!("the {what} {user:?}"));
                }
            }
            if !used_by.is_empty() {
                return Err(SettingsError::BoardDeclarationInUse {
                    what: "colour",
                    name,
                    used_by,
                });
            }
            conn.run("DELETE FROM board_colours WHERE name = ?1", [name.as_str()])
                .seal()?;
            Ok(())
        })
        .await
    }

    /// Every declared card kind or entry label, in display order.
    ///
    /// # Errors
    /// Storage failure.
    pub async fn board_tags(&self, tags: BoardTags) -> Result<Vec<BoardTagDecl>, SettingsError> {
        Ok(util::list_drained(
            self.conn(),
            &format!(
                "SELECT name, label, colour, position, uuid FROM {} ORDER BY position, name",
                tags.table()
            ),
            None,
            row_to_tag,
        )
        .await?
        .items)
    }

    /// Refuses a filter naming a kind the board does not declare.
    ///
    /// # Errors
    /// An unknown declaration or a database read failure.
    pub async fn check_board_kind_filter(&self, kinds: &[String]) -> Result<(), SettingsError> {
        let declared = self.board_tags(BoardTags::CardKinds).await?;
        for name in kinds {
            if !declared.iter().any(|kind| kind.name == *name) {
                return Err(SettingsError::UnknownBoardDeclaration {
                    what: "card kind",
                    name: name.clone(),
                    declared: declared
                        .iter()
                        .map(|kind| match &kind.label {
                            Some(label) if label != &kind.name => {
                                format!("{label} ({})", kind.name)
                            }
                            _ => kind.name.clone(),
                        })
                        .collect(),
                });
            }
        }
        Ok(())
    }

    /// Declares a card kind or entry label, or changes the words and colour of
    /// one already declared. A new one lands after every other.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardDeclaration`] for a name a reader could not
    /// tell apart or blank words, [`SettingsError::UnknownBoardDeclaration`]
    /// for a colour the board does not offer; storage failure.
    pub async fn board_tag_declare(
        &self,
        tags: BoardTags,
        name: &str,
        label: Option<&str>,
        colour: Option<&str>,
    ) -> Result<BoardTagDecl, SettingsError> {
        checked_name(tags.what(), name)?;
        checked_label(tags.what(), name, label)?;
        let (name, label, colour) = (
            name.to_owned(),
            label.map(str::to_owned),
            colour.map(str::to_owned),
        );
        self.board_change(move |conn| {
            offered_colour(conn, colour.as_deref())?;
            let table = tags.table();
            let position = next_position(conn, table)?;
            conn.run(
                &format!(
                    "INSERT INTO {table} (name, label, colour, position) VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(name) DO UPDATE SET label = excluded.label, colour = excluded.colour"
                ),
                (name.as_str(), label, colour, position),
            )
            .seal()?;
            conn.query(
                &format!("SELECT name, label, colour, position, uuid FROM {table} WHERE name = ?1"),
                [name.as_str()],
            )
            .seal()?
            .next()
            .map(|row| row_to_tag(&row))
            .ok_or_else(|| SettingsError::CorruptRow(format!("{name:?} not read back")))?
        })
        .await
    }

    /// Removes a card kind or entry label. A card or an entry that carries it
    /// keeps the name, and the board shows it plain.
    ///
    /// # Errors
    /// [`SettingsError::UnknownBoardDeclaration`] for one not declared;
    /// storage failure.
    pub async fn board_tag_remove(&self, tags: BoardTags, name: &str) -> Result<(), SettingsError> {
        let name = name.to_owned();
        self.board_change(move |conn| {
            let table = tags.table();
            let declared: Vec<String> = conn
                .query(
                    &format!("SELECT name FROM {table} ORDER BY position, name"),
                    (),
                )
                .seal()?
                .map(|row| row.get::<String>(0).seal())
                .collect::<Result<_, _>>()?;
            if !declared.contains(&name) {
                return Err(SettingsError::UnknownBoardDeclaration {
                    what: tags.what(),
                    name,
                    declared,
                });
            }
            conn.run(
                &format!("DELETE FROM {table} WHERE name = ?1"),
                [name.as_str()],
            )
            .seal()?;
            Ok(())
        })
        .await
    }

    /// Whether the board shows the Archived lane. A file with no row reads as
    /// shipped: hidden.
    ///
    /// # Errors
    /// A malformed row or storage failure.
    pub async fn board_archived_lane(&self) -> Result<ArchivedLane, SettingsError> {
        match self.setting_get(BOARD_ARCHIVED_LANE_KEY).await? {
            Some(entry) => Ok(serde_json::from_value(entry.value)?),
            None => Ok(SHIPPED_ARCHIVED_LANE),
        }
    }

    /// Shows or hides the Archived lane.
    ///
    /// # Errors
    /// Storage failure.
    pub async fn board_archived_lane_set(
        &self,
        shown: bool,
    ) -> Result<ArchivedLane, SettingsError> {
        let lane = ArchivedLane { shown };
        self.setting_set(BOARD_ARCHIVED_LANE_KEY, &serde_json::to_value(lane)?)
            .await?;
        Ok(lane)
    }

    /// How the board shows sub-cards. A file with no row reads as shipped:
    /// inside their parent.
    ///
    /// # Errors
    /// A malformed row or storage failure.
    pub async fn board_sub_cards(&self) -> Result<SubCards, SettingsError> {
        match self.setting_get(BOARD_SUB_CARDS_KEY).await? {
            Some(entry) => Ok(serde_json::from_value(entry.value)?),
            None => Ok(SHIPPED_SUB_CARDS),
        }
    }

    /// Shows sub-cards as their own cards, or inside their parent.
    ///
    /// # Errors
    /// Storage failure.
    pub async fn board_sub_cards_set(&self, separate: bool) -> Result<SubCards, SettingsError> {
        let view = SubCards { separate };
        self.setting_set(BOARD_SUB_CARDS_KEY, &serde_json::to_value(view)?)
            .await?;
        Ok(view)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(columns: &[BoardColumnDecl]) -> Vec<&str> {
        columns.iter().map(|c| c.name.as_str()).collect()
    }

    #[tokio::test]
    async fn current_file_gets_colours_without_overwriting_an_existing_choice() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let db = SettingsDb::open(&path).await.expect("open current file");
        db.board_column_set_colour("running", Some("teal"))
            .await
            .expect("existing choice");
        drop(db);
        let db = SettingsDb::open(&path).await.expect("reopen current file");
        db.seed_default_board_column_colours()
            .await
            .expect("seed existing file");
        let columns = db.vocab_column_list(None).await.expect("columns").items;
        assert_eq!(
            columns
                .iter()
                .find(|c| c.name == "ready")
                .unwrap()
                .colour
                .as_deref(),
            Some("blue")
        );
        assert_eq!(
            columns
                .iter()
                .find(|c| c.name == "running")
                .unwrap()
                .colour
                .as_deref(),
            Some("teal")
        );
    }

    #[tokio::test]
    async fn current_file_with_a_removed_colour_keeps_startup_available() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let db = SettingsDb::open(&path).await.expect("open current file");
        db.board_colour_remove("orange")
            .await
            .expect("remove unused colour");
        drop(db);
        let db = SettingsDb::open(&path).await.expect("reopen current file");
        let report = db
            .seed_default_board_column_colours()
            .await
            .expect("seed without missing colour");
        assert_eq!(report.skipped.len(), 1);
        assert_eq!(report.skipped[0].0, "running");
        assert!(report.skipped[0].1.contains("orange"), "{report:?}");
        let columns = db.vocab_column_list(None).await.expect("columns").items;
        assert!(
            columns
                .iter()
                .find(|c| c.name == "running")
                .unwrap()
                .colour
                .is_none()
        );
        assert_eq!(
            columns
                .iter()
                .find(|c| c.name == "ready")
                .unwrap()
                .colour
                .as_deref(),
            Some("blue")
        );
        assert!(
            db.board_column_set_colour("running", Some("orange"))
                .await
                .is_err()
        );
        db.board_colour_add("orange")
            .await
            .expect("offer colour again");
        let recovered = db
            .seed_default_board_column_colours()
            .await
            .expect("retry skipped default");
        assert!(recovered.skipped.is_empty());
        assert_eq!(recovered.updated, 1);
        let columns = db.vocab_column_list(None).await.expect("columns").items;
        assert_eq!(
            columns
                .iter()
                .find(|c| c.name == "running")
                .unwrap()
                .colour
                .as_deref(),
            Some("orange")
        );
    }

    #[tokio::test]
    async fn a_coloured_column_is_left_alone_even_when_its_shipped_colour_is_gone() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.board_column_set_colour("running", Some("teal"))
            .await
            .expect("the person's own colour");
        db.board_colour_remove("orange")
            .await
            .expect("remove the shipped colour");
        let report = db.seed_default_board_column_colours().await.expect("seed");
        assert!(report.skipped.is_empty(), "{report:?}");
        let columns = db.vocab_column_list(None).await.expect("columns").items;
        assert_eq!(
            columns
                .iter()
                .find(|c| c.name == "running")
                .unwrap()
                .colour
                .as_deref(),
            Some("teal")
        );
    }

    #[tokio::test]
    async fn shipped_state_colours_are_editable_declarations() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_board_column_colours().await.expect("seed");
        let columns = db.vocab_column_list(None).await.expect("columns").items;
        for (name, colour) in [
            ("backlog", "grey"),
            ("ready", "blue"),
            ("running", "orange"),
            ("blocked", "red"),
            ("waiting_on_human", "purple"),
            ("done", "green"),
        ] {
            let column = columns
                .iter()
                .find(|c| c.name == name)
                .expect("declared column");
            assert_eq!(column.colour.as_deref(), Some(colour), "{name}");
        }
        db.board_column_set_colour("running", Some("teal"))
            .await
            .expect("edit colour");
        db.board_column_set_colour("ready", None)
            .await
            .expect("clear colour");
        assert_eq!(
            db.seed_default_board_column_colours()
                .await
                .expect("reseed")
                .updated,
            0
        );
        let columns = db.vocab_column_list(None).await.expect("columns").items;
        assert_eq!(
            columns
                .iter()
                .find(|c| c.name == "running")
                .unwrap()
                .colour
                .as_deref(),
            Some("teal")
        );
        assert!(
            columns
                .iter()
                .find(|c| c.name == "ready")
                .unwrap()
                .colour
                .is_none()
        );
    }

    /// The shipped board: nine columns ending in a private Drafts, nine
    /// colours, four card kinds, three entry labels, and the Archived lane
    /// hidden, every row with its own uuid.
    #[tokio::test]
    async fn the_shipped_board_declares_drafts_registries_and_a_hidden_archive() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let columns = db.vocab_column_list(None).await.expect("columns").items;
        let drafts = columns.last().expect("columns");
        assert_eq!(drafts.name, "drafts");
        assert_eq!(drafts.label.as_deref(), Some("Drafts"));
        assert!(drafts.private && !drafts.hidden && drafts.colour.is_none());
        assert!(
            columns.iter().filter(|c| c.private).count() == 1,
            "only Drafts ships private"
        );
        let colours = db.board_colours().await.expect("colours");
        assert_eq!(colours.len(), 9);
        let kinds = db.board_tags(BoardTags::CardKinds).await.expect("kinds");
        assert_eq!(
            kinds.iter().map(|k| k.name.as_str()).collect::<Vec<_>>(),
            ["question", "note", "command", "attention"]
        );
        assert!(kinds.iter().all(|k| k.colour.is_some()), "{kinds:?}");
        let labels = db.board_tags(BoardTags::EntryLabels).await.expect("labels");
        assert_eq!(
            labels.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(),
            ["question", "escalation", "note"]
        );
        assert_eq!(
            db.board_archived_lane().await.expect("lane"),
            ArchivedLane { shown: false }
        );
        let mut uuids: Vec<&str> = colours
            .iter()
            .map(|c| c.uuid.as_str())
            .chain(kinds.iter().map(|k| k.uuid.as_str()))
            .chain(labels.iter().map(|l| l.uuid.as_str()))
            .collect();
        let count = uuids.len();
        uuids.sort_unstable();
        uuids.dedup();
        assert_eq!(uuids.len(), count, "every row its own uuid");
        assert!(uuids.iter().all(|u| u.len() == 36));
    }

    /// Add, rename, reorder, hide, show and remove a column; every refusal
    /// writes nothing and names what the board declares.
    #[tokio::test]
    async fn a_column_is_added_renamed_reordered_hidden_and_removed() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let added = db
            .board_column_add("review", Some("In review"))
            .await
            .expect("add");
        assert_eq!(added.label.as_deref(), Some("In review"));
        let all = db.vocab_column_list(None).await.expect("list").items;
        assert_eq!(all.last().map(|c| c.name.as_str()), Some("review"));

        let taken = db
            .board_column_add("review", None)
            .await
            .expect_err("taken");
        assert!(
            matches!(taken, SettingsError::InvalidBoardDeclaration { ref name, .. } if name == "review"),
            "{taken:?}"
        );
        for bad in ["", " padded", "line\nbreak"] {
            assert!(
                matches!(
                    db.board_column_add(bad, None).await,
                    Err(SettingsError::InvalidBoardDeclaration { .. })
                ),
                "{bad:?}"
            );
        }

        let renamed = db
            .board_column_rename("review", Some("Checking"))
            .await
            .expect("rename");
        assert_eq!(renamed.label.as_deref(), Some("Checking"));
        let unknown = db
            .board_column_rename("nowhere", Some("X"))
            .await
            .expect_err("unknown");
        let SettingsError::UnknownBoardDeclaration { declared, .. } = &unknown else {
            panic!("{unknown:?}");
        };
        assert!(
            declared.contains(&"Checking (review)".to_owned())
                && declared.contains(&"Waiting on you (waiting_on_human)".to_owned()),
            "the refusal names columns in the user's words: {declared:?}"
        );

        let mut order: Vec<String> = all.iter().rev().map(|c| c.name.clone()).collect();
        let reordered = db.board_column_reorder(&order).await.expect("reorder");
        assert_eq!(
            names(&reordered),
            order.iter().map(String::as_str).collect::<Vec<_>>()
        );
        order.pop();
        let short = db.board_column_reorder(&order).await.expect_err("short");
        assert!(matches!(
            short,
            SettingsError::InvalidBoardDeclaration { .. }
        ));
        let mut twice = order.clone();
        twice.push(order[0].clone());
        assert!(db.board_column_reorder(&twice).await.is_err());
        assert_eq!(
            names(&db.vocab_column_list(None).await.expect("list").items),
            names(&reordered),
            "a refused order writes nothing"
        );

        assert!(
            db.board_column_set_hidden("review", true)
                .await
                .expect("hide")
                .hidden
        );
        assert!(
            !db.board_column_set_hidden("review", false)
                .await
                .expect("show")
                .hidden
        );
        assert!(
            db.board_column_set_private("review", true)
                .await
                .expect("private")
                .private
        );
        assert_eq!(
            db.board_column_set_colour("review", Some("teal"))
                .await
                .expect("colour")
                .colour
                .as_deref(),
            Some("teal")
        );
        assert!(matches!(
            db.board_column_set_colour("review", Some("chartreuse"))
                .await,
            Err(SettingsError::UnknownBoardDeclaration { what: "colour", .. })
        ));

        db.board_column_remove("review").await.expect("remove");
        assert!(
            !db.vocab_column_list(None)
                .await
                .expect("list")
                .items
                .iter()
                .any(|c| c.name == "review")
        );
        let in_use = db
            .board_column_remove("waiting_on_human")
            .await
            .expect_err("an event moves steps there");
        assert!(
            matches!(&in_use, SettingsError::BoardDeclarationInUse { used_by, .. }
                if used_by.iter().any(|u| u.contains("human_gate_waiting"))),
            "{in_use:?}"
        );
    }

    /// A colour in use is never withdrawn from under its users; kinds and
    /// labels take only offered colours and can be redeclared and removed.
    #[tokio::test]
    async fn colours_kinds_and_labels_are_the_users() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.board_colour_add("mint").await.expect("add colour");
        assert!(db.board_colour_add("mint").await.is_err(), "taken");
        let kind = db
            .board_tag_declare(BoardTags::CardKinds, "idea", Some("Idea"), Some("mint"))
            .await
            .expect("declare kind");
        assert_eq!(kind.position, 4);
        let in_use = db.board_colour_remove("mint").await.expect_err("in use");
        assert!(
            matches!(&in_use, SettingsError::BoardDeclarationInUse { used_by, .. }
                if used_by == &["the card kind \"idea\"".to_owned()]),
            "{in_use:?}"
        );
        assert!(matches!(
            db.board_tag_declare(BoardTags::EntryLabels, "fyi", None, Some("nope"))
                .await,
            Err(SettingsError::UnknownBoardDeclaration { what: "colour", .. })
        ));
        let relabelled = db
            .board_tag_declare(BoardTags::CardKinds, "idea", Some("Thought"), None)
            .await
            .expect("redeclare");
        assert_eq!(
            (
                relabelled.label.as_deref(),
                relabelled.colour,
                relabelled.position
            ),
            (Some("Thought"), None, 4),
            "a redeclare keeps its place"
        );
        db.board_colour_remove("mint").await.expect("now unused");
        db.board_tag_remove(BoardTags::CardKinds, "idea")
            .await
            .expect("remove");
        assert!(matches!(
            db.board_tag_remove(BoardTags::CardKinds, "idea").await,
            Err(SettingsError::UnknownBoardDeclaration { .. })
        ));
    }

    /// The Archived lane shows and hides, and the choice is read back.
    #[tokio::test]
    async fn the_archived_lane_shows_and_hides() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert!(db.board_archived_lane_set(true).await.expect("show").shown);
        assert!(db.board_archived_lane().await.expect("read").shown);
        assert!(!db.board_archived_lane_set(false).await.expect("hide").shown);
    }

    /// Sub-cards ship inside their parent; the separate view switches on and
    /// off, and the choice is read back.
    #[tokio::test]
    async fn sub_cards_ship_inside_their_parent_and_the_view_switches() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(
            db.board_sub_cards().await.expect("shipped"),
            SubCards { separate: false }
        );
        assert!(db.board_sub_cards_set(true).await.expect("on").separate);
        assert!(db.board_sub_cards().await.expect("read").separate);
        assert!(!db.board_sub_cards_set(false).await.expect("off").separate);
        assert!(!db.board_sub_cards().await.expect("read").separate);
    }

    /// A user who removed Drafts does not get it back when the step replays,
    /// and a file from before the step gains it after every column it held.
    #[tokio::test]
    async fn drafts_is_seeded_once_after_the_files_own_columns() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let db = SettingsDb::open_before_command_step(&path)
            .await
            .expect("open");
        db.board_column_remove("drafts").await.expect("remove");
        db.conn()
            .execute_batch(&format!(
                "PRAGMA user_version = {};",
                crate::migrate::BOARD_CONTROL_STEP - 1
            ))
            .await
            .expect("rewind");
        drop(db);
        let db = SettingsDb::open_before_command_step(&path)
            .await
            .expect("replay");
        assert!(
            !db.vocab_column_list(None)
                .await
                .expect("list")
                .items
                .iter()
                .any(|c| c.name == "drafts"),
            "a replay must not bring back a column the user removed"
        );

        db.vocab_column_declare("later", 40).await.expect("declare");
        db.conn()
            .execute_batch(&format!(
                "ALTER TABLE workflow_board_columns DROP COLUMN private; \
                 ALTER TABLE workflow_board_columns DROP COLUMN hidden; \
                 PRAGMA user_version = {};",
                crate::migrate::BOARD_CONTROL_STEP - 1
            ))
            .await
            .expect("an old file");
        drop(db);
        let db = SettingsDb::open(&path).await.expect("upgrade");
        let columns = db.vocab_column_list(None).await.expect("list").items;
        let last = columns.last().expect("columns");
        assert_eq!((last.name.as_str(), last.position), ("drafts", 41));
        assert!(last.private);
    }
}
