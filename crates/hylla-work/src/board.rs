//! Board control: the one implementation of every change a person or an
//! agent makes to the board itself, behind the MCP tools, the CLI and the
//! desktop API alike, so no surface decides a rule on its own.
//!
//! A card change is one guarded write of the card, the column orders it
//! touches and the thread line that records it, with who made it and when.
//! The person's own changes are sent to the declared default recipients; an
//! agent's are recorded and sent to no one. A card in a column whose cards
//! are the person's alone is sent nowhere until it leaves, and its leaving
//! sends the whole card to the people it names and no one else; a card
//! naming no one cannot leave.
//!
//! Columns, card kinds, colours and entry labels are the user's declarations
//! in `settings.db`; a change naming one the board lacks is refused with the
//! board's own words for what it has.

use std::collections::{BTreeMap, BTreeSet};

use hylla_model::NodeId;
use hylla_settings::{
    BoardColumnDecl, BoardNames, BoardSettled, BoardTags, SettingsDb, SettingsError, shown_column,
};

use crate::assignment::Assignment;
use crate::head::BoardOrder;
use crate::queue::{DeletedDuties, QueueRules};
use crate::settings_request::DecisionsAhead;
use crate::{
    Author, BoardChange, CardChange, CardDeletion, ChangeLine, DeclaredColumns, OrderWrite, Place,
    Reader, Sight, WorkError, WorkGraph, WorkLimits, WorkNode, WorkNodeKind, WorkNodeVersion,
};

/// Why a board change was refused or failed. Every refusal names what it
/// refused and writes nothing.
#[derive(Debug, thiserror::Error)]
pub enum BoardControlError {
    /// The work graph refused or failed.
    #[error(transparent)]
    Work(Box<WorkError>),
    /// `settings.db` refused or failed.
    #[error(transparent)]
    Settings(Box<SettingsError>),
    /// A column still holding cards, archived ones included, was asked to go.
    #[error("the column {column} {}; nothing was removed", what_it_holds(cards))]
    ColumnNotEmpty {
        /// The column as the board shows it.
        column: String,
        /// Each card still in it, by title. Empty when the column is the
        /// person's alone and an agent asked: the agent has their yes to remove
        /// the column, never to read it, and learns no more than "not empty".
        cards: Vec<String>,
        /// The same cards, by id, in `cards`' order.
        ids: Vec<NodeId>,
    },
    /// An agent's change named no answer of the person's that says yes to
    /// exactly this change. Nothing was changed.
    #[error(
        "the {change} was not made: {missing}. Ask the person with hylla_question_ask, naming the change ({wanted}), and pass the id of their answer as approved_by"
    )]
    NotApproved {
        /// What was asked for, such as a column change.
        change: &'static str,
        /// The id given as the approval.
        approved_by: NodeId,
        /// What the approval lacks, in words.
        missing: String,
        /// What the question must name for this change.
        wanted: String,
    },
    /// The answer named already approved a change; one answer approves one.
    #[error(
        "the answer {answer} already approved a change ({used_by}); ask the person again for this {change}. Nothing was changed"
    )]
    ApprovalUsed {
        /// What was asked for, such as a column change.
        change: &'static str,
        /// The answer named.
        answer: NodeId,
        /// The thread line recording the change it approved.
        used_by: NodeId,
    },
    /// A card leaving the person's own column goes only to the people it
    /// names, so one that names no one stays where it is.
    #[error(
        "“{title}” goes to no one yet, so it stays in {column}. Pick who gets it first, then send it. Nothing was sent"
    )]
    NoRecipients {
        /// The card's title.
        title: String,
        /// The column it stays in, as the board shows it.
        column: String,
    },
    /// The writer may not change this card’s title or text.
    #[error("{}. Add a comment instead. Nothing was changed", edit_rights(maker, editors, *between_agents))]
    NotTheAuthor {
        /// Whether the orch exception applies to this kind of edit.
        between_agents: bool,
        /// Who made the card, by the name it goes by now.
        maker: String,
        /// Who else the card names to edit it, by current name.
        editors: Vec<String>,
    },
    /// Who may edit a card is its author's to say, and the person's own
    /// cards are the person's alone to edit.
    #[error("{reason}. Nothing was changed")]
    EditorsRefused {
        /// Why, in the board's words.
        reason: String,
    },
    /// An edit resending a card's links left out a link to a card whose work is still open.
    /// A card's links say what work it points at, so such a link goes only when the edit
    /// names it to go, by its key.
    #[error(
        "this edit drops {}, whose work is still open. Keep the link, settle that card first, or remove the link by its key. Nothing was changed",
        dropped_links(dropped)
    )]
    LinkDropOpen {
        /// Each link left out to an open card, in the card's order.
        dropped: Vec<OpenLink>,
    },
}

/// A link an edit would drop to a card whose work is still open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenLink {
    /// The link's key on the edited card.
    pub key: String,
    /// The target card's key; `None` when the editor may not see that card, so the refusal
    /// names only the link.
    pub card: Option<String>,
}

/// "the link `k` to card `c`", joined, for a drop refusal.
fn dropped_links(dropped: &[OpenLink]) -> String {
    let each: Vec<String> = dropped
        .iter()
        .map(|link| match &link.card {
            Some(card) => format!("the link `{}` to card `{card}`", link.key),
            None => format!("the link `{}` to a card you cannot see", link.key),
        })
        .collect();
    spoken_list(&each)
}

/// What a refused column removal says the column holds, naming nothing it was
/// not given. With no card named, an agent is reading about a column it cannot
/// see: it cannot empty that column, and its yes went when it claimed it, so the
/// words send it back to the person.
fn what_it_holds(cards: &[String]) -> String {
    if cards.is_empty() {
        return "is not empty. Ask the person to empty it; a new yes is needed then, since this one is spent".to_owned();
    }
    format!(
        "still holds {}: {}. Move or archive and delete them first",
        if cards.len() == 1 { "a card" } else { "cards" },
        cards.join(", ")
    )
}

fn edit_rights(maker: &str, editors: &[String], between_agents: bool) -> String {
    if maker == hylla_config::BOARD_SYSTEM {
        return "Only the developer or an orch writing under its live name claim can change a system card's title, text or links".to_owned();
    }
    let named = if editors.is_empty() {
        String::new()
    } else {
        format!("or {}, whom it names to edit it, ", spoken_list(editors))
    };
    let exception = if between_agents {
        " unless the writer is an orch"
    } else {
        ""
    };
    format!("Only {maker}, who made this card, {named}can change its title or text{exception}")
}

impl From<WorkError> for BoardControlError {
    fn from(e: WorkError) -> Self {
        Self::Work(Box::new(e))
    }
}

impl From<SettingsError> for BoardControlError {
    fn from(e: SettingsError) -> Self {
        Self::Settings(Box::new(e))
    }
}

/// Each name a recipients change in `thread` removed that the card, going to
/// `to` now, no longer goes to, by current name, once each. The card's own
/// list wins for it: whatever falls back on the declared defaults leaves
/// these out on this card, and on no other.
#[must_use]
pub fn taken_off(to: &[String], thread: &[WorkNode], names: &BoardNames) -> Vec<String> {
    let mut off: Vec<String> = Vec::new();
    for entry in thread {
        let Some(BoardChange::Recipients { removed, .. }) = &entry.change else {
            continue;
        };
        for name in removed {
            let current = names.current(name);
            if !to.iter().any(|t| names.current(t) == current) && !off.iter().any(|o| o == current)
            {
                off.push(current.to_owned());
            }
        }
    }
    off
}

/// The declared columns, read once for one change.
#[derive(Debug, Clone)]
pub struct BoardColumns {
    list: Vec<BoardColumnDecl>,
}

impl BoardColumns {
    /// Columns named in display order, each one in `private` the person's alone, with no
    /// label, colour or row id: for a caller that holds no `settings.db`, such as a test.
    #[must_use]
    pub fn new<'a>(names: impl IntoIterator<Item = &'a str>, private: &BTreeSet<String>) -> Self {
        Self {
            list: names
                .into_iter()
                .enumerate()
                .map(|(at, name)| BoardColumnDecl {
                    name: name.to_owned(),
                    label: None,
                    position: i64::try_from(at).unwrap_or(i64::MAX),
                    needs_human: false,
                    hidden: false,
                    private: private.contains(name),
                    colour: None,
                    uuid: String::new(),
                })
                .collect(),
        }
    }

    /// Every column, in display order.
    #[must_use]
    pub fn list(&self) -> &[BoardColumnDecl] {
        &self.list
    }

    /// The column `name`, or the refusal naming every column in the user's
    /// own words.
    ///
    /// # Errors
    /// [`SettingsError::UnknownBoardDeclaration`].
    pub fn get(&self, name: &str) -> Result<&BoardColumnDecl, SettingsError> {
        self.list.iter().find(|c| c.name == name).ok_or_else(|| {
            SettingsError::UnknownBoardDeclaration {
                what: "column",
                name: name.to_owned(),
                declared: self.list.iter().map(shown_column).collect(),
            }
        })
    }

    /// The words the board shows for `name`: its label, else its name.
    #[must_use]
    pub fn shown(&self, name: &str) -> String {
        self.list
            .iter()
            .find(|c| c.name == name)
            .and_then(|c| c.label.clone())
            .unwrap_or_else(|| name.to_owned())
    }

    /// Whether `name`'s cards are the person's alone. An undeclared column is
    /// not private.
    #[must_use]
    pub fn is_private(&self, name: &str) -> bool {
        self.list.iter().any(|c| c.name == name && c.private)
    }

    /// Whether `name`'s cards wait on the person (declared `needs_human`): his to move once
    /// he has answered. An undeclared column does not.
    #[must_use]
    pub fn needs_human(&self, name: &str) -> bool {
        self.list.iter().any(|c| c.name == name && c.needs_human)
    }

    /// The names of every column whose cards are the person's alone.
    #[must_use]
    pub fn private(&self) -> BTreeSet<String> {
        self.list
            .iter()
            .filter(|c| c.private)
            .map(|c| c.name.clone())
            .collect()
    }

    /// The columns a card may be written into.
    ///
    /// # Errors
    /// [`WorkError::EmptyColumn`] or [`WorkError::PaddedName`] for a stored
    /// name no write could have made.
    pub fn declared(&self) -> Result<DeclaredColumns, WorkError> {
        DeclaredColumns::with_ids(
            self.list
                .iter()
                .map(|c| (c.name.clone(), Some(c.uuid.clone()))),
        )
    }
}

/// The declared columns.
///
/// # Errors
/// Storage failure.
pub async fn board_columns(settings: &SettingsDb) -> Result<BoardColumns, SettingsError> {
    Ok(BoardColumns {
        list: settings.vocab_column_list(None).await?.items,
    })
}

/// The declared settled columns. A board that declares none settles no column.
///
/// # Errors
/// A stored row that does not read, or storage failure.
pub async fn board_settled(settings: &SettingsDb) -> Result<BoardSettled, SettingsError> {
    Ok(settings.board_settled().await?.unwrap_or(BoardSettled {
        settled_columns: Vec::new(),
    }))
}

/// "Your order" of every column, with the archived cards, read at one write.
///
/// # Errors
/// Storage failure or a malformed row.
pub async fn board_order(work: &WorkGraph) -> Result<BoardOrder, WorkError> {
    let head = work.head().await?;
    // Read after the view, so every card in it has its first version here.
    let created = work.first_versions(WorkNodeKind::Card).await?;
    head.board_order(&created)
}

/// Refuses an entry label the board does not declare, naming those it does.
/// Answers the words the board shows for the label: the person's own words
/// for it, else its name.
///
/// # Errors
/// [`SettingsError::UnknownBoardDeclaration`] or storage failure.
pub async fn check_entry_label(
    settings: &SettingsDb,
    label: Option<&str>,
) -> Result<Option<String>, SettingsError> {
    Ok(check_tag(settings, BoardTags::EntryLabels, label)
        .await?
        .map(|t| t.label.unwrap_or(t.name)))
}

async fn check_tag(
    settings: &SettingsDb,
    tags: BoardTags,
    name: Option<&str>,
) -> Result<Option<hylla_settings::BoardTagDecl>, SettingsError> {
    let Some(name) = name else {
        return Ok(None);
    };
    let declared = settings.board_tags(tags).await?;
    if let Some(found) = declared.iter().find(|t| t.name == name) {
        return Ok(Some(found.clone()));
    }
    Err(SettingsError::UnknownBoardDeclaration {
        what: tags.what(),
        name: name.to_owned(),
        declared: declared
            .iter()
            .map(|t| match &t.label {
                Some(label) if *label != t.name => format!("{label} ({})", t.name),
                _ => t.name.clone(),
            })
            .collect(),
    })
}

async fn check_colour(settings: &SettingsDb, colour: Option<&str>) -> Result<(), SettingsError> {
    let Some(colour) = colour else {
        return Ok(());
    };
    let offered = settings.board_colours().await?;
    if offered.iter().any(|c| c.name == colour) {
        return Ok(());
    }
    Err(SettingsError::UnknownBoardDeclaration {
        what: "colour",
        name: colour.to_owned(),
        declared: offered.into_iter().map(|c| c.name).collect(),
    })
}

/// `cards` with `card` taken out and put back at `position`, counted from
/// the top; a place past the end is the end.
fn placed(cards: &[NodeId], card: &NodeId, position: usize) -> Vec<NodeId> {
    let mut out: Vec<NodeId> = cards.iter().filter(|id| *id != card).cloned().collect();
    out.insert(position.min(out.len()), card.clone());
    out
}

/// A place counted from one, as a person reads it.
fn ordinal(position: usize) -> usize {
    position.saturating_add(1)
}

/// Names as a sentence says them: "a", "a and b", "a, b and c".
fn spoken_list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// What [`Board::patch`] changes on a card: its title and text when given, and its links by
/// key. Every field left at its default changes nothing.
#[derive(Debug, Clone, Default)]
pub struct CardPatch {
    /// The new title, one line.
    pub title: Option<String>,
    /// The new text.
    pub body: Option<String>,
    /// Links that join the card, each under a key it does not hold.
    pub links_add: crate::ItemLinks,
    /// Keys of links that go, each one the card holds.
    pub links_remove: Vec<String>,
}

/// How a card edit changes its links.
enum LinkEdit {
    /// These replace every link the card holds.
    Replace(crate::ItemLinks),
    /// These join and these keys go; every other link stays as stored.
    ByKey {
        add: crate::ItemLinks,
        remove: Vec<String>,
    },
}

/// A move's or an archive's card state and whether it wrote anything.
#[derive(Debug)]
pub struct MoveOutcome {
    /// The card version after the operation.
    pub card: WorkNode,
    /// Who requested this operation, not necessarily the card version's writer.
    pub actor: Author,
    /// False when the card was already where requested and nothing was written.
    pub changed: bool,
    /// Why what the operation released was not pushed to the agents it held. It
    /// stands, and each of them is handed its work by its next event.
    pub queue_push_failed: Option<String>,
    /// The duties this move finished in its own write, in id order: its mover's
    /// own work on the card, moved into a releasing column by that work's assignee.
    pub finished: Vec<NodeId>,
    /// The cards under this card that its move into the queue's declared column moved
    /// there in its own write, in the order they moved: every free card under it, at any
    /// depth.
    pub entered: Vec<NodeId>,
    /// What the queue left undone beside this move, which stands: its declared column takes
    /// no card ([`crate::QueueRules::moves_into_fault`]), so a card this move frees or a
    /// card under it stays where it is, or the free cards under the card could not be moved
    /// with it, and why. `None` when nothing was left undone.
    pub queue_warning: Option<String>,
}

/// What a move writes on its card: the change, the column orders it touches, its
/// thread line, the columns it goes by, and the pin the move read at.
struct Landing<'c> {
    change: CardChange,
    orders: Vec<OrderWrite>,
    line: ChangeLine,
    columns: &'c BoardColumns,
    at: hylla_model::Snapshot,
}

/// What a move's own write landed: the card as moved, the duties it finished, the cards
/// under it that it moved, and what the queue left undone beside it.
struct Landed {
    card: WorkNode,
    finished: Vec<NodeId>,
    entered: Vec<NodeId>,
    warning: Option<String>,
}

/// The queue's part a move lands in its own write.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Joined {
    /// The mover's own duties on the card, which a move into a releasing column finishes.
    Finish,
    /// The free cards under the card, which a move into the queue's declared column starts.
    Enter,
}

/// What released the node a push follows, which says whether a card it frees moves.
#[derive(Clone, Copy)]
enum Freed<'c> {
    /// The event released the node itself, as an answer does.
    Itself,
    /// The event released nothing new, as an archive or a restore does.
    InPlace,
    /// The card moved from `from` to `to`: it released the card only when `to` releases
    /// work and `from` does not.
    Moved { from: &'c str, to: &'c str },
}

/// What [`Board::delete_card`] did.
#[derive(Debug)]
pub struct BoardDeletion {
    /// What the delete closed and which of the card's duties it ended.
    pub deleted: CardDeletion,
    /// Why the queue's step after the delete failed, or a row on the board it
    /// could not read. The delete stands; the duties it did not end are in
    /// [`CardDeletion::assignments_left`].
    pub queue_push_failed: Option<String>,
}

/// What a change of who a card goes to did.
#[derive(Debug)]
pub struct RecipientsSet {
    /// The card as changed.
    pub card: WorkNode,
    /// The names this change added, by current name, in the order given;
    /// empty when nothing changed.
    pub added: Vec<String>,
}

/// The board in one work graph and one `settings.db`.
pub struct Board<'a> {
    claim: Option<&'a hylla_settings::BoardNameClaim>,
    work: &'a WorkGraph,
    settings: &'a SettingsDb,
}

impl<'a> Board<'a> {
    /// The board over `work` and the declarations in `settings`.
    #[must_use]
    pub fn new(work: &'a WorkGraph, settings: &'a SettingsDb) -> Self {
        Self {
            work,
            settings,
            claim: None,
        }
    }

    /// Binds the live board name for edits. Without a claim (CLI `--author`, pinned
    /// helpers and serves without a channel), no orch rights apply.
    #[must_use]
    pub fn with_claim(self, claim: &'a hylla_settings::BoardNameClaim) -> Self {
        Self {
            claim: Some(claim),
            ..self
        }
    }

    /// "Your order" of every column, with the archived cards.
    ///
    /// # Errors
    /// Storage failure or a malformed row.
    pub async fn order(&self) -> Result<BoardOrder, BoardControlError> {
        Ok(board_order(self.work).await?)
    }

    /// Every stored version of card `id`, oldest first: the text it had
    /// before each edit stays here.
    ///
    /// # Errors
    /// A missing node, malformed row or storage failure.
    pub async fn history(&self, id: &NodeId) -> Result<Vec<WorkNodeVersion>, BoardControlError> {
        Ok(self.work.history(id).await?)
    }

    /// Who a change by `by` on `card` is sent to: the declared default
    /// recipients when the person made it, less any `card` took off, no one
    /// when an agent did, and no one at all while the card is the person's
    /// alone. A draft the person sent went to the people picked and no one
    /// else, so its later changes go to those it names now, never to a
    /// default.
    async fn recipients(
        &self,
        by: &Author,
        sent: bool,
        card: &WorkNode,
    ) -> Result<Vec<String>, BoardControlError> {
        if !by.is_developer() || !sent {
            return Ok(Vec::new());
        }
        let names = self.settings.board_names().await?;
        if self.work.sent_from_private(&card.id).await? {
            let mut own: Vec<String> = Vec::new();
            for name in &card.to {
                let name = names.current(name).to_owned();
                if name != hylla_config::BOARD_SYSTEM && !own.contains(&name) {
                    own.push(name);
                }
            }
            return Ok(own);
        }
        let defaults = self
            .settings
            .board_recipients()
            .await?
            .map(|r| r.default)
            .unwrap_or_default();
        let off = self.work.taken_off(card, &names).await?;
        Ok(defaults
            .into_iter()
            .filter(|n| {
                n != hylla_config::BOARD_SYSTEM && !off.iter().any(|o| o == names.current(n))
            })
            .collect())
    }

    /// Who made `card`, and whether `by` is them. One name is one writer
    /// unless both carry ids, read without minting one, that differ: a name
    /// taken over by a new session after the maker's ended is someone else.
    async fn maker_of(
        &self,
        card: &WorkNode,
        by: &Author,
        names: &hylla_settings::BoardNames,
    ) -> Result<(Author, bool), BoardControlError> {
        let maker = self.work.maker(&card.id).await?;
        let same_name = names.current(maker.as_str()) == names.current(by.as_str());
        let by_id = by.id().or_else(|| names.id_of(by.as_str()));
        let same_id = match (maker.id(), by_id) {
            (Some(made), Some(now)) => made == now,
            _ => true,
        };
        let is_maker = same_name && same_id;
        Ok((maker, is_maker))
    }

    /// Only the exact name the launcher record holds grants its type's rights,
    /// not an alias or a name the record once held.
    async fn is_orch(&self, by: &Author) -> Result<bool, SettingsError> {
        let Some(claim) = self.claim.filter(|claim| claim.name() == by.as_str()) else {
            return Ok(false);
        };
        let Some(record) = self
            .settings
            .agent_record_holding_name(claim.name())
            .await?
        else {
            return Ok(false);
        };
        Ok(self
            .settings
            .agent_type_get(&record.agent.type_id)
            .await?
            .is_some_and(|kind| kind.declaration.name == "orch"))
    }

    async fn may_edit_system(
        &self,
        by: &Author,
        names: &hylla_settings::BoardNames,
    ) -> Result<bool, SettingsError> {
        Ok(
            names.current(by.as_str()) == names.current(crate::DEVELOPER)
                || self.is_orch(by).await?,
        )
    }

    /// System cards never grant rights by name, even on a row listing editors.
    async fn check_writer(
        &self,
        card: &WorkNode,
        by: &Author,
    ) -> Result<Reader, BoardControlError> {
        let names = self.settings.board_names().await?;
        let writer_name = names.current(by.as_str());
        let person = names.current(crate::DEVELOPER);
        let writer = if writer_name == person {
            Reader::Person
        } else {
            Reader::Agent
        };
        let (maker, is_maker) = self.maker_of(card, by, &names).await?;
        if maker.is_system() {
            return if self.may_edit_system(by, &names).await? {
                Ok(writer)
            } else {
                Err(BoardControlError::NotTheAuthor {
                    between_agents: false,
                    maker: maker.as_str().to_owned(),
                    editors: Vec::new(),
                })
            };
        }
        if is_maker {
            return Ok(writer);
        }
        let editors: Vec<String> = card
            .editors
            .iter()
            .map(|e| names.current(e).to_owned())
            .collect();
        let maker_name = names.current(maker.as_str());
        let between_agents = !maker.is_developer() && maker_name != person && writer_name != person;
        if between_agents && (editors.iter().any(|e| e == writer_name) || self.is_orch(by).await?) {
            return Ok(writer);
        }
        Err(BoardControlError::NotTheAuthor {
            between_agents,
            maker: maker_name.to_owned(),
            editors,
        })
    }

    async fn write(
        &self,
        card: &WorkNode,
        change: CardChange,
        orders: Vec<OrderWrite>,
        line: ChangeLine,
        columns: &BoardColumns,
    ) -> Result<WorkNode, BoardControlError> {
        Ok(self
            .work
            .change_card(card, change, orders, line, &columns.declared()?)
            .await?)
    }

    /// The column a board card is in, refusing a run's card.
    fn column_of(card: &WorkNode) -> Result<&str, WorkError> {
        if card.kind != WorkNodeKind::Card {
            return Err(WorkError::WrongKind {
                id: card.id.clone(),
                expected: WorkNodeKind::Card,
                found: card.kind,
            });
        }
        card.column
            .as_deref()
            .ok_or_else(|| WorkError::NotABoardCard {
                id: card.id.clone(),
            })
    }

    /// Moves `card` to `column`, at `position` in "Your order" when one is
    /// given. Without a position a card that changes column arrives on top,
    /// and one that stays where it is changes nothing. A card put back where
    /// it already is writes nothing either.
    ///
    /// A card leaving the person's own column for one that is not is sent to
    /// the people it names and no one else.
    ///
    /// # Errors
    /// [`SettingsError::UnknownBoardDeclaration`] for an undeclared column,
    /// [`BoardControlError::NoRecipients`] for a card leaving the person's
    /// own column that names no one, [`WorkError::NotABoardCard`] for a run's
    /// card, [`WorkError::Drift`] when the card or an order changed since it
    /// was read; storage failure.
    pub async fn place(
        &self,
        card: &WorkNode,
        by: &Author,
        column: &str,
        position: Option<usize>,
    ) -> Result<WorkNode, BoardControlError> {
        Ok(self.place_outcome(card, by, column, position).await?.card)
    }

    /// Moves a card without confusing an unchanged card version with a no-op.
    ///
    /// # Errors
    /// The same declaration, drift and storage errors as [`Self::place`].
    pub fn place_outcome(
        &self,
        card: &WorkNode,
        by: &Author,
        column: &str,
        position: Option<usize>,
    ) -> impl Future<Output = Result<MoveOutcome, BoardControlError>> {
        // A plain function, not an async one: a forwarding future would add its own
        // poll frame to the move's stack.
        self.place_outcome_speaking(card, by, None, column, position)
    }

    /// [`Self::place_outcome`] for a caller that speaks for `speaks_for`, the session
    /// its serve holds, when it has one. A move into a releasing column by that
    /// session finishes its unfinished duties on the card in the move's own write,
    /// and frees what waits on them, as its own report of each would. A duty that
    /// cannot finish refuses the whole move, and so does a move written as someone
    /// else while that session has unfinished work on the card. Every other move,
    /// one with no `speaks_for` among them, stops what it stops as before.
    ///
    /// A move by anyone of a card that is not archived into the queue's declared column
    /// (`moves_into` of `board.queue`) moves every free card under it there too, at any
    /// depth, in the move's own write, and hands their agents what they do next; the
    /// outcome lists them in [`MoveOutcome::entered`]. A card with work on it is free
    /// when one of its rows waits on nothing open, as a release that frees it would move
    /// it; a card with no work on it only groups others and stays, and the cards under it
    /// are judged the same way. A queue with no declared column, or one that hands out
    /// nothing on a release, moves none. A declared column that takes no card moves none
    /// either, and [`MoveOutcome::queue_warning`] says so. It says why too when starting the
    /// cards under the card fails: the card then moves alone.
    ///
    /// # Errors
    /// As [`Self::place`]; [`WorkError::BadAssignment`] when a duty cannot finish or
    /// `by` is not `speaks_for` while that session has unfinished work on the card;
    /// a row on the board that cannot be read, for such a move; [`WorkError::Drift`]
    /// when rival writes to those duties outlasted the declared wait. Nothing lands.
    pub fn place_outcome_speaking(
        &self,
        card: &WorkNode,
        by: &Author,
        speaks_for: Option<&Author>,
        column: &str,
        position: Option<usize>,
    ) -> impl Future<Output = Result<MoveOutcome, BoardControlError>> {
        // Plain, as `place_outcome` is, and boxed, so a move's callers up to the IPC command
        // hold a pointer rather than copies of its whole state.
        Box::pin(
            self.place_outcome_after_read(card, by, speaks_for, column, position, || {
                std::future::ready(())
            }),
        )
    }

    /// [`Self::place_outcome_speaking`], with `after_read` run once, after the first
    /// read of the duties a move finishes, or of the cards it moves under it, and before
    /// it lands: where a rival can land unseen by that read.
    async fn place_outcome_after_read<F, Fut>(
        &self,
        card: &WorkNode,
        by: &Author,
        speaks_for: Option<&Author>,
        column: &str,
        position: Option<usize>,
        after_read: F,
    ) -> Result<MoveOutcome, BoardControlError>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        let outcome = |card, changed| MoveOutcome {
            card,
            actor: by.clone(),
            changed,
            queue_push_failed: None,
            finished: Vec::new(),
            entered: Vec::new(),
            queue_warning: None,
        };
        let from = Self::column_of(card)?.to_owned();
        let columns = board_columns(self.settings).await?;
        columns.get(column)?;
        // An archived card takes no place in any column.
        let place = position.filter(|_| !card.archived);
        if from == column && place.is_none() {
            return Ok(outcome(self.work.current(card).await?, false));
        }
        // One pin for the order shown and the order nodes it came from, so each
        // new list is anchored on what it was made from. This move costs what the
        // columns it touches hold: only a place in one needs that column's cards.
        let at = self.work.high_water().await?;
        let pin = at;
        let target = vec![column.to_owned()];
        let touched = if from == column {
            target.clone()
        } else {
            vec![from.clone(), column.to_owned()]
        };
        let head = self.work.column_orders_head_at(&touched, at).await?;
        let now = if place.is_some() {
            let orders = self.work.card_orders_in_columns_at(&target, at).await?;
            head.board_order_from_orders(&orders)?
                .columns
                .remove(column)
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let mut orders = Vec::new();
        if from == column
            && let Some(position) = place
        {
            let next = placed(&now, &card.id, position);
            if next == now {
                return Ok(outcome(self.work.current(card).await?, false));
            }
            let at = next
                .iter()
                .position(|id| *id == card.id)
                .unwrap_or(position);
            orders.push(OrderWrite {
                column: column.to_owned(),
                read: head.order_node(column)?,
                cards: next,
            });
            let private = columns.is_private(column);
            let line = ChangeLine {
                author: by.clone(),
                body: if private {
                    crate::PRIVATE_MOVE_WORDS.to_owned()
                } else {
                    format!(
                        "Moved to place {} in {}.",
                        ordinal(at),
                        columns.shown(column)
                    )
                },
                change: BoardChange::Reordered {
                    column: column.to_owned(),
                    position: at,
                },
                to: self.recipients(by, !private, card).await?,
            };
            let card = self
                .write(card, CardChange::default(), orders, line, &columns)
                .await?;
            return Ok(outcome(card, true));
        }
        // The card leaves its place in the column it is leaving.
        if let Some(list) = head.order_node(&from)?
            && let Some(cards) = list.order.clone()
            && cards.contains(&card.id)
        {
            orders.push(OrderWrite {
                column: from.clone(),
                read: Some(list),
                cards: cards.into_iter().filter(|id| *id != card.id).collect(),
            });
        }
        let mut at = None;
        if let Some(position) = place {
            let next = placed(&now, &card.id, position);
            at = next.iter().position(|id| *id == card.id);
            orders.push(OrderWrite {
                column: column.to_owned(),
                read: head.order_node(column)?,
                cards: next,
            });
        }
        let (was_private, now_private) = (columns.is_private(&from), columns.is_private(column));
        let revealed = was_private && !now_private;
        let concealed = !was_private && now_private;
        // Leaving the person's own column sends the card to whom it names and
        // no one else; naming no one, it stays.
        let named = if revealed {
            let names = self.settings.board_names().await?;
            let mut own: Vec<String> = Vec::new();
            for name in &card.to {
                let name = names.current(name).to_owned();
                if !own.contains(&name) {
                    own.push(name);
                }
            }
            if own.is_empty() {
                return Err(BoardControlError::NoRecipients {
                    title: card.title.clone().unwrap_or_default(),
                    column: columns.shown(&from),
                });
            }
            Some(own)
        } else {
            None
        };
        // These words outlive the column's privacy, so they name nothing from
        // inside it: the line that sends a card says only where it is now.
        let body = if was_private && now_private {
            crate::PRIVATE_MOVE_WORDS.to_owned()
        } else {
            let mut body = if revealed {
                format!("Moved to {}.", columns.shown(column))
            } else {
                format!(
                    "Moved from {} to {}.",
                    columns.shown(&from),
                    columns.shown(column)
                )
            };
            if let Some(at) = at
                && !concealed
            {
                body.push_str(&format!(" Put at place {}.", ordinal(at)));
            }
            body
        };
        let line = ChangeLine {
            author: by.clone(),
            body,
            change: BoardChange::Moved {
                from: from.clone(),
                to: column.to_owned(),
                position: at,
                revealed,
                concealed,
            },
            // Leaving the person's own column sends the card; entering one
            // sends this line; moving among them sends nothing. An agent's
            // change is sent to no one.
            to: match named {
                Some(own) if by.is_developer() => own,
                Some(_) => Vec::new(),
                None => {
                    self.recipients(by, !(was_private && now_private), card)
                        .await?
                }
            },
        };
        let change = CardChange {
            column: Some(column.to_owned()),
            ..CardChange::default()
        };
        let landing = Landing {
            change,
            orders,
            line,
            columns: &columns,
            at: pin,
        };
        let Landed {
            card,
            finished,
            entered,
            warning,
        } = self
            .land_move(card, by, speaks_for, landing, after_read)
            .await?;
        let queue_push_failed = self
            .release_after(
                &card.id,
                by,
                Freed::Moved {
                    from: &from,
                    to: column,
                },
            )
            .await
            .err()
            .map(|e| e.to_string());
        Ok(MoveOutcome {
            queue_push_failed,
            finished,
            entered,
            queue_warning: warning,
            ..outcome(card, true)
        })
    }

    /// Lands a move of `card` as `landing` says. A move that speaks for a session
    /// with unfinished duties on the card, into a releasing column, finishes them in
    /// the same write ([`WorkGraph::finish_on_move`]). A move of a card that is not
    /// archived into the queue's declared column moves every free card under it there in
    /// the same write ([`WorkGraph::enter_on_move`]). Either part is built again when a
    /// rival changed one of its rows first; a rival on the card, or on a card under it that
    /// it moves, refuses it. Answers the card as moved, the duties it finished and the cards
    /// under it that it moved. A queue whose names do not check adds nothing here, and the
    /// release after the move says why. A move that speaks for no session moves the card
    /// alone when the queue cannot be read, and so does a move that would only start the
    /// cards under it when its names do not check; when the settled columns or those cards
    /// cannot be read, or starting them fails, it moves the card alone and its warning says
    /// why. A queue whose declared column takes no card is warned of too.
    async fn land_move<F, Fut>(
        &self,
        card: &WorkNode,
        by: &Author,
        speaks_for: Option<&Author>,
        landing: Landing<'_>,
        after_read: F,
    ) -> Result<Landed, BoardControlError>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        let Landing {
            change,
            orders,
            line,
            columns,
            at,
        } = landing;
        // Every way the card moves alone ends in the one write below, so this future holds
        // one write rather than one for each way.
        let warning = 'alone: {
            let into = change.column.clone().unwrap_or_default();
            // A move that speaks for no one stands without the queue: the release after it
            // says why the queue could not be read.
            let queue = match self.settings.board_queue().await {
                Ok(queue) => queue,
                Err(error) if speaks_for.is_some() => return Err(error.into()),
                Err(_) => None,
            };
            // A move whose release would move a card it frees, or that would start a card
            // under it, says so when the queue's declared column takes no card.
            let mut fault = None;
            if let Some(queue) = &queue {
                let releases = |column: &str| queue.released_columns.iter().any(|c| c == column);
                let frees = releases(&into) && !card.column.as_deref().is_some_and(releases);
                let starts = !card.archived && queue.moves_into.as_deref() == Some(into.as_str());
                if (frees || starts)
                    && queue
                        .triggers
                        .contains(&hylla_settings::QueueTrigger::Released)
                    && let Some(why) = crate::queue::moves_into_fault(queue, columns)
                    && self
                        .work
                        .move_would_start_work(&card.id, queue, (frees, starts), at)
                        .await
                {
                    fault = Some(why);
                }
            }
            let joined = queue.as_ref().and_then(|queue| {
                if speaks_for.is_some() && queue.released_columns.contains(&into) {
                    Some(Joined::Finish)
                } else if !card.archived && queue.moves_into.as_deref() == Some(into.as_str()) {
                    Some(Joined::Enter)
                } else {
                    None
                }
            });
            let (Some(joined), Some(queue)) = (joined, queue) else {
                break 'alone fault;
            };
            // Starting the cards under the card never stops its move: on any failure of that
            // part the card moves alone, and the outcome says why the cards under it stayed.
            let alone = |error: &dyn std::fmt::Display| {
                fault.clone().or_else(|| {
                    Some(format!(
                        "the card moved, but the free cards under it stayed where they are, \
                         since moving them into {} failed: {error}",
                        columns.shown(&into)
                    ))
                })
            };
            // A move that finishes duties fails on what it cannot read. A move that only
            // starts the cards under its card stands without them, and a card with none reads
            // no more.
            let read = async {
                let under = match joined {
                    Joined::Enter => {
                        let under = self
                            .work
                            .cards_under_at(std::slice::from_ref(&card.id), at)
                            .await?;
                        if under.is_empty() {
                            return Ok(None);
                        }
                        under
                    }
                    Joined::Finish => Vec::new(),
                };
                let names = self.settings.board_names().await?;
                if queue.check_names(&names).is_err() {
                    return Ok(None);
                }
                let settled = board_settled(self.settings).await?;
                let declared = columns.declared()?;
                Ok::<_, BoardControlError>(Some((under, names, settled, declared)))
            };
            let (under, names, settled, declared) = match read.await {
                Ok(Some(read)) => read,
                Err(error) if joined == Joined::Finish => return Err(error),
                Ok(None) => break 'alone fault,
                Err(error) => break 'alone alone(&error),
            };
            let sight = Sight::of(Reader::Agent, columns);
            let rules = QueueRules {
                queue: &queue,
                sight: &sight,
                names: &names,
                columns,
                settled: &settled,
            };
            let retry = crate::WriteRetry::new(self.work.lock);
            let mut after_read = Some(after_read);
            loop {
                let built = match (joined, speaks_for) {
                    (Joined::Finish, Some(speaks_for)) => self
                        .work
                        .finish_on_move(&card.id, by.as_str(), speaks_for.as_str(), rules)
                        .await?
                        .map(|finish| (finish.parts, finish.finished, Vec::new())),
                    (Joined::Enter, _) => match self
                        .work
                        .enter_on_move(&card.id, &under, by.as_str(), at, rules)
                        .await
                    {
                        Ok(entry) => entry.map(|entry| (entry.parts, Vec::new(), entry.entered)),
                        Err(error) => break 'alone alone(&error),
                    },
                    (Joined::Finish, None) => None,
                };
                let Some((parts, finished, entered)) = built else {
                    break 'alone fault;
                };
                if let Some(after_read) = after_read.take() {
                    after_read().await;
                }
                let landed = self
                    .work
                    .change_card_read_at(
                        card,
                        change.clone(),
                        orders.clone(),
                        line.clone(),
                        &declared,
                        None,
                        parts,
                    )
                    .await;
                match landed {
                    Ok(moved) => {
                        return Ok(Landed {
                            card: moved,
                            finished,
                            entered,
                            warning: fault,
                        });
                    }
                    // A rival on a duty leaves the card's own read standing.
                    Err(WorkError::Drift { id, .. })
                        if WorkNodeKind::of_id(&id) == Some(WorkNodeKind::Assignment)
                            && retry.again() => {}
                    // The card moves alone, and its own write says what refuses it.
                    Err(other) if joined == Joined::Enter => break 'alone alone(&other),
                    Err(other) => return Err(other.into()),
                }
            }
        };
        let card = self.write(card, change, orders, line, columns).await?;
        Ok(Landed {
            card,
            finished: Vec::new(),
            entered: Vec::new(),
            warning,
        })
    }

    /// Hands over what `blocker` released, now it has landed: a card moved,
    /// archived or restored, or a question answered. A queue that was never
    /// declared pushes nothing. Answers each assignment handed over.
    ///
    /// # Errors
    /// `settings.db` failing or refusing its rows; [`WorkError::Drift`] when
    /// rival writes outlasted the declared wait; storage failure. Nothing the
    /// release follows is undone.
    pub async fn release(
        &self,
        blocker: &NodeId,
        by: &Author,
    ) -> Result<Vec<Assignment>, BoardControlError> {
        self.release_after(blocker, by, Freed::Itself).await
    }

    /// As [`Self::release`], after an event that `freed` says: a card it freed moves only
    /// when the event itself released `blocker`.
    async fn release_after(
        &self,
        blocker: &NodeId,
        by: &Author,
        freed: Freed<'_>,
    ) -> Result<Vec<Assignment>, BoardControlError> {
        let Some(queue) = self.settings.board_queue().await? else {
            return Ok(Vec::new());
        };
        let releases = |column: &str| queue.released_columns.iter().any(|c| c == column);
        let moves = match freed {
            Freed::Itself => true,
            Freed::InPlace => false,
            Freed::Moved { from, to } => releases(to) && !releases(from),
        };
        let names = self.settings.board_names().await?;
        queue.check_names(&names)?;
        let columns = board_columns(self.settings).await?;
        let settled = board_settled(self.settings).await?;
        let sight = Sight::of(Reader::Agent, &columns);
        Ok(self
            .work
            .queue_released_moving(
                blocker,
                by.as_str(),
                QueueRules {
                    queue: &queue,
                    sight: &sight,
                    names: &names,
                    columns: &columns,
                    settled: &settled,
                },
                moves,
            )
            .await?)
    }

    /// Deletes `expected` with its thread, as [`WorkGraph::delete_card`] does, then
    /// ends the card's duties and releases what the delete stopped, as one more
    /// write. A board with no queue declared ends nothing.
    ///
    /// # Errors
    /// As [`WorkGraph::delete_card`]: nothing was deleted. A failure after the
    /// delete landed is in [`BoardDeletion::queue_push_failed`] instead.
    pub async fn delete_card(&self, expected: &WorkNode) -> Result<BoardDeletion, WorkError> {
        let deleted = self.work.delete_card(expected).await?;
        Ok(self.end_deleted(deleted).await)
    }

    /// [`Self::delete_card`] for a caller that showed a person the thread first, as
    /// [`WorkGraph::delete_card_seen`] takes it.
    ///
    /// # Errors
    /// As [`WorkGraph::delete_card_seen`]: nothing was deleted.
    pub async fn delete_card_seen(
        &self,
        expected: &WorkNode,
        thread: &BTreeSet<NodeId>,
    ) -> Result<BoardDeletion, WorkError> {
        let deleted = self.work.delete_card_seen(expected, thread).await?;
        Ok(self.end_deleted(deleted).await)
    }

    /// Ends the duties of the card `deleted` closed and releases what it stopped.
    /// The delete has landed, so a failure here is said beside it and undoes
    /// nothing.
    ///
    /// A delete stops offers: on work on the card, waiting on it or on one of its
    /// questions. An agent that reads that stop goes idle, so this write must tell
    /// it again. A node gone frees nothing it stopped, so each such agent is handed
    /// only its next work, by an event naming no source.
    async fn end_deleted(&self, mut deleted: CardDeletion) -> BoardDeletion {
        // A second write: if it fails, the duties stay open on a card that is gone,
        // which the queue's defects read shows. A rare edge, card
        // edge-a-delete-whose-second-write-fails-leaves-its-duties-open-2026-11-17.
        let queue_push_failed = match self.settle_deleted(&deleted).await {
            Ok(settled) => {
                // A duty finished before the delete is not open, so it is not left.
                deleted
                    .assignments_left
                    .retain(|id| !settled.ended.contains(id) && !settled.finished.contains(id));
                deleted.duties_ended = settled.ended;
                settled.unreadable.map(|error| error.to_string())
            }
            Err(error) => Some(error.to_string()),
        };
        BoardDeletion {
            deleted,
            queue_push_failed,
        }
    }

    /// The queue's one write after `deleted` landed: the card's duties ended, and
    /// what the delete closed and ended, released. A queue never declared does
    /// nothing.
    async fn settle_deleted(
        &self,
        deleted: &CardDeletion,
    ) -> Result<DeletedDuties, BoardControlError> {
        let Some(queue) = self.settings.board_queue().await? else {
            return Ok(DeletedDuties::default());
        };
        let names = self.settings.board_names().await?;
        queue.check_names(&names)?;
        let columns = board_columns(self.settings).await?;
        let settled = board_settled(self.settings).await?;
        let sight = Sight::of(Reader::Agent, &columns);
        let rules = QueueRules {
            queue: &queue,
            sight: &sight,
            names: &names,
            columns: &columns,
            settled: &settled,
        };
        Ok(self
            .work
            .queue_deleted(deleted, &queue.writes_as, rules)
            .await?)
    }

    /// Pins `card` to the top of its column, or unpins it. A card already as
    /// asked writes nothing.
    ///
    /// # Errors
    /// [`WorkError::NotABoardCard`], [`WorkError::Drift`] or storage failure.
    pub async fn pin(
        &self,
        card: &WorkNode,
        by: &Author,
        pinned: bool,
    ) -> Result<WorkNode, BoardControlError> {
        let column = Self::column_of(card)?.to_owned();
        if card.pinned == pinned {
            return Ok(self.work.node(&card.id).await?);
        }
        let columns = board_columns(self.settings).await?;
        let (body, change) = if pinned {
            ("Pinned to the top.".to_owned(), BoardChange::Pinned)
        } else {
            ("Unpinned.".to_owned(), BoardChange::Unpinned)
        };
        let line = ChangeLine {
            author: by.clone(),
            body,
            change,
            to: self
                .recipients(by, !columns.is_private(&column), card)
                .await?,
        };
        let card_change = CardChange {
            pinned: Some(pinned),
            ..CardChange::default()
        };
        self.write(card, card_change, Vec::new(), line, &columns)
            .await
    }

    /// Archives `card`, or restores it to its column. Nothing on it is
    /// deleted. A card already as asked writes nothing.
    ///
    /// # Errors
    /// [`WorkError::NotABoardCard`], [`WorkError::Drift`] or storage failure.
    pub async fn archive(
        &self,
        card: &WorkNode,
        by: &Author,
        archived: bool,
    ) -> Result<WorkNode, BoardControlError> {
        Ok(self.archive_outcome(card, by, archived).await?.card)
    }

    /// [`Self::archive`], saying what it wrote and whether what it stopped or
    /// freed reached the agents it holds: an archive is a stop their read says,
    /// so a restore must tell them again.
    ///
    /// # Errors
    /// The same as [`Self::archive`].
    pub async fn archive_outcome(
        &self,
        card: &WorkNode,
        by: &Author,
        archived: bool,
    ) -> Result<MoveOutcome, BoardControlError> {
        let column = Self::column_of(card)?.to_owned();
        if card.archived == archived {
            return Ok(MoveOutcome {
                card: self.work.node(&card.id).await?,
                actor: by.clone(),
                changed: false,
                queue_push_failed: None,
                finished: Vec::new(),
                entered: Vec::new(),
                queue_warning: None,
            });
        }
        let columns = board_columns(self.settings).await?;
        let (body, change) = if archived {
            ("Archived.".to_owned(), BoardChange::Archived)
        } else {
            (
                format!("Restored to {}.", columns.shown(&column)),
                BoardChange::Restored,
            )
        };
        let line = ChangeLine {
            author: by.clone(),
            body,
            change,
            to: self
                .recipients(by, !columns.is_private(&column), card)
                .await?,
        };
        let card_change = CardChange {
            archived: Some(archived),
            ..CardChange::default()
        };
        let card = self
            .write(card, card_change, Vec::new(), line, &columns)
            .await?;
        let queue_push_failed = self
            .release_after(&card.id, by, Freed::InPlace)
            .await
            .err()
            .map(|e| e.to_string());
        Ok(MoveOutcome {
            card,
            actor: by.clone(),
            changed: true,
            queue_push_failed,
            finished: Vec::new(),
            entered: Vec::new(),
            queue_warning: None,
        })
    }

    /// Puts `card` under the board card `parent`, or takes it out from under
    /// its parent with `None`. Only the parent link changes: the card keeps
    /// its id, text, thread, column and sub-cards, and a thread line records
    /// who made the change and both parents. The line's text names no
    /// parent: each reader names them when it reads it, so a parent that is
    /// or turns private is never named to an agent. Asking for the parent it
    /// already has writes nothing.
    ///
    /// # Errors
    /// [`WorkError::NotABoardCard`], [`WorkError::SelfParent`],
    /// [`WorkError::ParentLoop`], [`WorkError::UnknownParent`],
    /// [`WorkError::WrongKind`], [`WorkError::Drift`] or storage failure.
    pub async fn reparent(
        &self,
        card: &WorkNode,
        by: &Author,
        parent: Option<&NodeId>,
    ) -> Result<WorkNode, BoardControlError> {
        let column = Self::column_of(card)?.to_owned();
        if let Some(parent) = parent {
            if *parent == card.id {
                return Err(WorkError::SelfParent {
                    card: card.id.clone(),
                }
                .into());
            }
            self.work.check_parent(parent).await?;
        }
        let columns = board_columns(self.settings).await?;
        // The store sets the line's change and text from the parent it finds
        // in the same try as the write.
        let line = ChangeLine {
            author: by.clone(),
            body: String::new(),
            change: BoardChange::Reparented {
                from: None,
                to: parent.cloned(),
            },
            to: self
                .recipients(by, !columns.is_private(&column), card)
                .await?,
        };
        Ok(self.work.reparent_card(card, parent, line).await?)
    }

    /// Changes `card`'s title, its text, or both. On agent cards,
    /// named editors and orchs may edit alongside the maker. Only the
    /// developer or an orch with a live claim may edit a system card.
    /// Deleting a last reference as the person drops the link. A new reference
    /// without a link refuses the save. Old unmatched keys do not block it.
    /// The card's earlier text stays in its history, and the thread line says
    /// what changed: while the card's column is the person's alone, only what
    /// kind of thing changed. Giving what the card already holds writes
    /// nothing.
    ///
    /// # Errors
    /// [`BoardControlError::NotTheAuthor`] for a writer without edit rights,
    /// [`WorkError::EmptyTitle`], [`WorkError::BadTitle`] or
    /// [`WorkError::TooLong`] under `limits`, [`WorkError::NotABoardCard`],
    /// [`WorkError::Drift`], or storage failure.
    pub fn edit(
        &self,
        card: &WorkNode,
        by: &Author,
        title: Option<String>,
        body: Option<String>,
        limits: &WorkLimits,
    ) -> impl Future<Output = Result<WorkNode, BoardControlError>> {
        // Plain, as `edit_with_links` is, for the same reason.
        self.edit_with_links(card, by, title, body, None, limits)
    }

    /// The saved card and the keys removed with their last reference, in card order.
    ///
    /// # Errors
    /// As [`edit`](Self::edit), including a new reference with no link behind it.
    pub fn edit_outcome(
        &self,
        card: &WorkNode,
        by: &Author,
        title: Option<String>,
        body: Option<String>,
        limits: &WorkLimits,
    ) -> impl Future<Output = Result<(WorkNode, Vec<String>), BoardControlError>> {
        Box::pin(self.edit_links_as(card, by, title, body, None, limits))
    }

    /// [`edit`](Self::edit), with the links the card's new text makes, which
    /// replace the ones it had, in the same write: a linked file not already
    /// on the card is attached to it. With `None`, a person's text edit
    /// removes the links whose last reference was deleted.
    ///
    /// A replacement list cannot silently omit a link to open work. A
    /// person's text deletion and [`patch`](Self::patch) remove by key.
    /// A card is settled when it is archived, or in a column `board.settled`
    /// declares. Each left-out card is looked up alone, so the check costs one
    /// row per link dropped, never a read of the board.
    ///
    /// # Errors
    /// As [`edit`](Self::edit), plus every refusal of
    /// [`LinkError`](crate::LinkError) a link meets,
    /// [`BoardControlError::LinkDropOpen`], and
    /// [`SettingsError::Undeclared`] when a card link is left out on a board
    /// that declares no settled columns.
    pub fn edit_with_links(
        &self,
        card: &WorkNode,
        by: &Author,
        title: Option<String>,
        body: Option<String>,
        links: Option<crate::ItemLinks>,
        limits: &WorkLimits,
    ) -> impl Future<Output = Result<WorkNode, BoardControlError>> {
        // A plain function over a boxed edit: an edit's caller holds a pointer, not copies of
        // its whole state, which in a debug build pass a 2 MiB worker stack.
        let edit = Box::pin(self.edit_links_as(
            card,
            by,
            title,
            body,
            links.map(LinkEdit::Replace),
            limits,
        ));
        async move { Ok(edit.await?.0) }
    }

    /// Changes `card`'s title, text and links by key, as one write: each key
    /// in `patch.links_remove` goes, each link in `patch.links_add` joins, and
    /// every other link stays exactly as stored, its file pin and person id
    /// untouched. Naming a link to go is how a link to an open card goes.
    ///
    /// # Errors
    /// As [`edit`](Self::edit), plus [`LinkError::KeyUnknown`](crate::LinkError::KeyUnknown),
    /// [`LinkError::KeyTaken`](crate::LinkError::KeyTaken) and every refusal of
    /// [`LinkError`](crate::LinkError) an added link meets.
    pub async fn patch(
        &self,
        card: &WorkNode,
        by: &Author,
        patch: CardPatch,
        limits: &WorkLimits,
    ) -> Result<WorkNode, BoardControlError> {
        let CardPatch {
            title,
            body,
            links_add,
            links_remove,
        } = patch;
        let links =
            (!links_add.links.is_empty() || !links_remove.is_empty()).then_some(LinkEdit::ByKey {
                add: links_add,
                remove: links_remove,
            });
        self.edit_links_as(card, by, title, body, links, limits)
            .await
            .map(|(edited, _)| edited)
    }

    /// Refuses `links` replacing `card`'s when they leave out a link to a card
    /// whose work is still open, naming each such link. A card the editor may
    /// not see is named by the link's key alone.
    async fn refuse_open_drops(
        &self,
        card: &WorkNode,
        by: &Author,
        links: &crate::ItemLinks,
    ) -> Result<(), BoardControlError> {
        let kept: BTreeSet<&NodeId> = links
            .links
            .iter()
            .filter_map(|l| match &l.target {
                crate::NewLinkTarget::Card(id) => Some(id),
                _ => None,
            })
            .collect();
        let dropped: Vec<(&str, &NodeId)> = card
            .links
            .iter()
            .filter_map(|l| match &l.target {
                crate::LinkTarget::Card { id } if !kept.contains(id) => Some((l.key.as_str(), id)),
                _ => None,
            })
            .collect();
        if dropped.is_empty() {
            return Ok(());
        }
        let settled = self.settings.require_board_settled().await?;
        let columns = board_columns(self.settings).await?;
        let sight = Sight::of(
            if by.is_developer() {
                Reader::Person
            } else {
                Reader::Agent
            },
            &columns,
        );
        let at = self.work.high_water().await?;
        let mut open = Vec::new();
        for (key, id) in dropped {
            // A card no longer on the board has no work left open.
            let Some(target) = self.work.card_at(id, at).await? else {
                continue;
            };
            if settled.settles(target.node.archived, target.column.as_deref()) {
                continue;
            }
            let seen = sight.sees_place(Place::Card {
                column: target.column.as_deref(),
            });
            open.push(OpenLink {
                key: key.to_owned(),
                card: seen.then_some(target.key),
            });
        }
        if open.is_empty() {
            Ok(())
        } else {
            Err(BoardControlError::LinkDropOpen { dropped: open })
        }
    }

    /// [`edit`](Self::edit) with `links` changing the card's links in the same write.
    async fn edit_links_as(
        &self,
        card: &WorkNode,
        by: &Author,
        title: Option<String>,
        body: Option<String>,
        links: Option<LinkEdit>,
        limits: &WorkLimits,
    ) -> Result<(WorkNode, Vec<String>), BoardControlError> {
        let column = Self::column_of(card)?.to_owned();
        let writer = self.check_writer(card, by).await?;
        if let Some(LinkEdit::Replace(links)) = &links {
            self.refuse_open_drops(card, by, links).await?;
        }
        let title = title.filter(|t| card.title.as_deref() != Some(t.as_str()));
        let body = body.filter(|b| *b != card.body);
        if let Some(title) = &title {
            limits.check_title(title)?;
        }
        if let Some(body) = &body {
            // A card's text may be blank; only its length is bounded.
            if !body.trim().is_empty() {
                limits.check_body("body", body)?;
            }
        }
        if title.is_none() && body.is_none() && links.is_none() {
            return Ok((self.work.node(&card.id).await?, Vec::new()));
        }
        let dropped = match (writer, &links, &body) {
            (Reader::Person, None, Some(text)) => {
                crate::link::deleted_references(&card.body, text, &card.links)
                    .map_err(WorkError::from)?
            }
            _ => Vec::new(),
        };
        let links = if dropped.is_empty() {
            links
        } else {
            Some(LinkEdit::ByKey {
                add: crate::ItemLinks::none(),
                remove: dropped.clone(),
            })
        };
        // Read apart from the write, in another file: a column turning private
        // between the two stores public words, and no re-read follows.
        let columns = board_columns(self.settings).await?;
        let private = columns.is_private(&column);
        // A line outlives the column's privacy and the card's sending, so one
        // written while private says what kind of thing changed, never what
        // it was. A title or text edit that also changes a file says only the
        // title or text words.
        let links_only = private && title.is_none() && body.is_none();
        let changes_files = match &links {
            Some(LinkEdit::Replace(links)) if links_only => {
                self.work.links_change_files(card, links).await?
            }
            Some(LinkEdit::ByKey { add, remove }) if links_only => {
                add.links
                    .iter()
                    .any(|l| matches!(l.target, crate::NewLinkTarget::File { .. }))
                    || card.links.iter().any(|l| {
                        remove.contains(&l.key)
                            && matches!(l.target, crate::LinkTarget::File { .. })
                    })
            }
            _ => false,
        };
        let mut line_text = match (&title, &body, &links) {
            (None, None, Some(_)) if changes_files => "Changed its files.".to_owned(),
            (None, None, _) => "Edited the links.".to_owned(),
            (Some(_), None, _) if private => crate::PRIVATE_TITLE_WORDS.to_owned(),
            (Some(title), None, _) => format!(
                "Renamed from “{}” to “{title}”.",
                card.title.as_deref().unwrap_or_default()
            ),
            (None, Some(_), _) if private => crate::PRIVATE_TEXT_WORDS.to_owned(),
            (None, Some(_), _) => "Edited the text.".to_owned(),
            (Some(_), Some(_), _) if private => crate::PRIVATE_TITLE_AND_TEXT_WORDS.to_owned(),
            (Some(title), Some(_), _) => format!(
                "Renamed from “{}” to “{title}” and edited the text.",
                card.title.as_deref().unwrap_or_default()
            ),
        };
        // Private edit lines are exact privacy markers. Never add keys to them.
        if !private && !dropped.is_empty() {
            line_text.push_str(if dropped.len() == 1 {
                " Removed link: "
            } else {
                " Removed links: "
            });
            line_text.push_str(&dropped.join(", "));
            line_text.push('.');
        }
        let line = ChangeLine {
            author: by.clone(),
            body: line_text,
            change: BoardChange::Edited {
                title: title.is_some(),
                body: body.is_some(),
            },
            to: self.recipients(by, !private, card).await?,
        };
        let change = CardChange {
            title,
            body,
            ..CardChange::default()
        };
        let edited = match links {
            None => self.write(card, change, Vec::new(), line, &columns).await?,
            Some(LinkEdit::Replace(links)) => {
                self.work
                    .change_card_with_links(card, change, line, &columns.declared()?, links)
                    .await?
            }
            Some(LinkEdit::ByKey { add, remove }) => {
                self.work
                    .change_card_links_by_key(card, change, line, &columns.declared()?, add, remove)
                    .await?
            }
        };
        Ok((edited, dropped))
    }

    /// Changes who `card` itself goes to, to `to`, each a current name the
    /// caller has checked. A thread line names who made the change and each
    /// name added and removed; while the card's column is the person's alone
    /// its words are
    /// [`PRIVATE_RECIPIENTS_WORDS`](crate::PRIVATE_RECIPIENTS_WORDS), and name
    /// no one.
    ///
    /// The line never goes to whom it adds: the card itself, now addressed to
    /// them, is their one notice. One added back who already received the
    /// card is told by the line instead, since the card is theirs already.
    /// Nor does it go to whom it removes, who hear nothing more. Giving the
    /// names the card already goes to writes nothing.
    ///
    /// # Errors
    /// [`WorkError::NotABoardCard`], [`WorkError::BadRecipient`],
    /// [`WorkError::Drift`], or storage failure.
    pub async fn set_recipients(
        &self,
        card: &WorkNode,
        by: &Author,
        to: Vec<String>,
    ) -> Result<WorkNode, BoardControlError> {
        self.set_recipients_outcome(card, by, to)
            .await
            .map(|outcome| outcome.card)
    }

    /// [`Self::set_recipients`], which also says the names the change added.
    ///
    /// # Errors
    /// As [`Self::set_recipients`].
    pub async fn set_recipients_outcome(
        &self,
        card: &WorkNode,
        by: &Author,
        to: Vec<String>,
    ) -> Result<RecipientsSet, BoardControlError> {
        let column = Self::column_of(card)?.to_owned();
        let names = self.settings.board_names().await?;
        let current = |name: &String| names.current(name).to_owned();
        let mut next: Vec<String> = Vec::new();
        for name in to.iter().map(current) {
            if name == hylla_config::BOARD_SYSTEM {
                return Err(WorkError::BadRecipient {
                    name,
                    reason: "system is not a recipient",
                }
                .into());
            }
            if !next.contains(&name) {
                next.push(name);
            }
        }
        let was: Vec<String> = card.to.iter().map(current).collect();
        let added: Vec<String> = next.iter().filter(|n| !was.contains(n)).cloned().collect();
        let removed: Vec<String> = was.iter().filter(|n| !next.contains(n)).cloned().collect();
        if added.is_empty() && removed.is_empty() {
            return Ok(RecipientsSet {
                card: self.work.node(&card.id).await?,
                added,
            });
        }
        let columns = board_columns(self.settings).await?;
        let private = columns.is_private(&column);
        let mut line_to: Vec<String> = self
            .recipients(by, !private, card)
            .await?
            .into_iter()
            .filter(|n| {
                let n = names.current(n);
                !added.iter().any(|a| a == n) && !removed.iter().any(|r| r == n)
            })
            .collect();
        if !private {
            let receipts = self
                .work
                .receipts_of(std::slice::from_ref(&card.id))
                .await?;
            let received = |name: &str| {
                receipts.get(&card.id).is_some_and(|list| {
                    list.iter().any(|r| {
                        names.current(&r.to) == name && r.stage == crate::ReceiptStage::Received
                    })
                })
            };
            for name in &added {
                if received(name) && !line_to.contains(name) {
                    line_to.push(name.clone());
                }
            }
        }
        // The words outlive the column's privacy, so while private they name
        // no one. The change keeps the names, for what the card took off.
        let body = if private {
            crate::PRIVATE_RECIPIENTS_WORDS.to_owned()
        } else {
            let mut said = Vec::new();
            if !added.is_empty() {
                said.push(format!("Added {}.", spoken_list(&added)));
            }
            if !removed.is_empty() {
                said.push(format!("Removed {}.", spoken_list(&removed)));
            }
            said.join(" ")
        };
        let line = ChangeLine {
            author: by.clone(),
            body,
            change: BoardChange::Recipients {
                added: added.clone(),
                removed,
            },
            to: line_to,
        };
        let change = CardChange {
            to: Some(next),
            ..CardChange::default()
        };
        let card = self.write(card, change, Vec::new(), line, &columns).await?;
        Ok(RecipientsSet { card, added })
    }

    /// Permanently give an agent card to the project, clearing its grants.
    /// Only this act sets the mark; ordinary card changes have no ownership field.
    ///
    /// # Errors
    /// Refuses a stale version, a non-agent card or a writer without system rights.
    pub async fn make_project_owned(
        &self,
        card: &WorkNode,
        by: &Author,
    ) -> Result<WorkNode, BoardControlError> {
        let current = self.work.current(card).await?;
        let column = Self::column_of(&current)?;
        let names = self.settings.board_names().await?;
        if !self.may_edit_system(by, &names).await? {
            return Err(BoardControlError::EditorsRefused { reason: "Only the developer or an orch writing under its live name claim can give a card to the project".into() });
        }
        let maker = self.work.maker(&current.id).await?;
        if maker.is_system() || names.current(maker.as_str()) == names.current(crate::DEVELOPER) {
            return Err(BoardControlError::EditorsRefused {
                reason: "Only an agent's card can be given to the project".into(),
            });
        }
        let columns = board_columns(self.settings).await?;
        let mut next = current.clone();
        next.author = self.work.identified(by.clone()).await?;
        next.uuid = uuid::Uuid::new_v4();
        next.project_owned = true;
        next.editors.clear();
        let line = ChangeLine {
            author: next.author.clone(),
            body: "Made this card the project's. Its maker is now system.".into(),
            change: BoardChange::Editors {
                added: Vec::new(),
                removed: current
                    .editors
                    .iter()
                    .map(|name| names.current(name).to_owned())
                    .collect(),
            },
            to: self
                .recipients(by, !columns.is_private(column), &current)
                .await?,
        };
        crate::check_recipients(&line.to)?;
        let rider = self.work.change_rider(&current.id, line)?;
        self.work
            .land_revisions(vec![(current, next.clone())], vec![rider], None, None)
            .await?;
        Ok(next)
    }

    /// Changes who besides its author may edit `card`'s title and text, to
    /// `editors`, each a name. Only the author names them, never an editor,
    /// and the person's own cards name none: nobody but the person edits
    /// those. A thread line names each name added and removed. Giving the
    /// names the card already names writes nothing. On a system card only
    /// the developer or a live orch may clear old names; none may be added.
    ///
    /// # Errors
    /// [`BoardControlError::EditorsRefused`] for an unauthorized change, for
    /// the person's own card, or for naming the author or the person;
    /// [`WorkError::NotABoardCard`], [`WorkError::BadRecipient`] for a name
    /// a reader could not tell apart, [`WorkError::Drift`], or storage
    /// failure.
    pub async fn set_editors(
        &self,
        card: &WorkNode,
        by: &Author,
        editors: Vec<String>,
    ) -> Result<WorkNode, BoardControlError> {
        let column = Self::column_of(card)?.to_owned();
        let names = self.settings.board_names().await?;
        let (maker, is_maker) = self.maker_of(card, by, &names).await?;
        let maker_name = names.current(maker.as_str()).to_owned();
        if maker.is_developer() {
            return Err(BoardControlError::EditorsRefused {
                reason: "Nobody but the person edits the person's own cards, so this card names no editor".to_owned(),
            });
        }
        if maker.is_system() {
            if !self.may_edit_system(by, &names).await? {
                return Err(BoardControlError::EditorsRefused {
                    reason: "Only the developer or an orch writing under its live name claim can clear a system card's editor list".to_owned(),
                });
            }
            if !editors.is_empty() {
                return Err(BoardControlError::EditorsRefused {
                    reason:
                        "A system card cannot name editors. Send an empty list to clear old names"
                            .to_owned(),
                });
            }
        } else if !is_maker {
            return Err(BoardControlError::EditorsRefused {
                reason: format!("Only {maker_name}, who made this card, names who may edit it"),
            });
        }
        let current = |name: &String| names.current(name).to_owned();
        let mut next: Vec<String> = Vec::new();
        for name in editors.iter().map(current) {
            if !next.contains(&name) {
                next.push(name);
            }
        }
        crate::check_recipients(&next)?;
        if let Some(own) = next
            .iter()
            .find(|n| **n == maker_name || n.as_str() == names.current(crate::DEVELOPER))
        {
            return Err(BoardControlError::EditorsRefused {
                reason: format!(
                    "{own} is not named as an editor: the author edits its own card, and the person cannot edit an agent's card"
                ),
            });
        }
        let was: Vec<String> = card.editors.iter().map(current).collect();
        let added: Vec<String> = next.iter().filter(|n| !was.contains(n)).cloned().collect();
        let removed: Vec<String> = was.iter().filter(|n| !next.contains(n)).cloned().collect();
        if added.is_empty() && removed.is_empty() {
            return Ok(self.work.node(&card.id).await?);
        }
        let columns = board_columns(self.settings).await?;
        let mut said = Vec::new();
        if !added.is_empty() {
            said.push(format!("{} may edit it now.", spoken_list(&added)));
        }
        if maker.is_system() {
            said.push("Cleared the system card's editor list.".to_owned());
        } else if !removed.is_empty() {
            said.push(format!("{} may no longer edit it.", spoken_list(&removed)));
        }
        let line = ChangeLine {
            author: by.clone(),
            body: said.join(" "),
            change: BoardChange::Editors { added, removed },
            to: self
                .recipients(by, !columns.is_private(&column), card)
                .await?,
        };
        let change = CardChange {
            editors: Some(next),
            ..CardChange::default()
        };
        self.write(card, change, Vec::new(), line, &columns).await
    }

    /// Sets `card`'s kind, its colour, or both; `Some(None)` clears one. A
    /// kind and a colour must be ones the board declares.
    /// Giving what the card already holds writes nothing.
    ///
    /// # Errors
    /// [`SettingsError::UnknownBoardDeclaration`] for an undeclared kind or
    /// colour, [`WorkError::NotABoardCard`], [`WorkError::Drift`], or
    /// storage failure.
    pub async fn style(
        &self,
        card: &WorkNode,
        by: &Author,
        kind: Option<Option<String>>,
        colour: Option<Option<String>>,
    ) -> Result<WorkNode, BoardControlError> {
        let column = Self::column_of(card)?.to_owned();
        let kind = kind.filter(|k| *k != card.card_kind);
        let colour = colour.filter(|c| *c != card.colour);
        if let Some(kind) = &kind {
            check_tag(self.settings, BoardTags::CardKinds, kind.as_deref()).await?;
        }
        if let Some(colour) = &colour {
            check_colour(self.settings, colour.as_deref()).await?;
        }
        if kind.is_none() && colour.is_none() {
            return Ok(self.work.node(&card.id).await?);
        }
        let mut said = Vec::new();
        match &kind {
            Some(Some(k)) => said.push(format!("set the kind to {k}")),
            Some(None) => said.push("cleared the kind".to_owned()),
            None => {}
        }
        match &colour {
            Some(Some(c)) => said.push(format!("set the colour to {c}")),
            Some(None) => said.push("cleared the colour".to_owned()),
            None => {}
        }
        let mut body = said.join(" and ");
        if let Some(first) = body.get(..1) {
            body = format!("{}{}.", first.to_uppercase(), &body[1..]);
        }
        let columns = board_columns(self.settings).await?;
        let after_kind = kind.clone().unwrap_or_else(|| card.card_kind.clone());
        let after_colour = colour.clone().unwrap_or_else(|| card.colour.clone());
        let line = ChangeLine {
            author: by.clone(),
            body,
            change: BoardChange::Styled {
                kind: after_kind,
                colour: after_colour,
            },
            to: self
                .recipients(by, !columns.is_private(&column), card)
                .await?,
        };
        let change = CardChange {
            card_kind: kind,
            colour,
            ..CardChange::default()
        };
        self.write(card, change, Vec::new(), line, &columns).await
    }

    /// Every card in column `name`, archived ones included, by id, with its
    /// title as a refusal quotes it.
    async fn held_in(&self, name: &str) -> Result<BTreeMap<NodeId, String>, WorkError> {
        let head = self.work.head().await?;
        let mut held: BTreeMap<NodeId, String> = BTreeMap::new();
        for id in head.ids_of(WorkNodeKind::Card) {
            if head.column_of(&id)?.as_deref() == Some(name) {
                let node = head.node(&id)?;
                let title = node.title.unwrap_or_else(|| id.as_str().to_owned());
                held.insert(id, format!("“{title}”"));
            }
        }
        Ok(held)
    }

    /// Removes column `name` as `by`, refused while any card sits in it,
    /// archived cards included, since a restored card would land in a column
    /// the board no longer has.
    ///
    /// The cards live in `work.db` and the column in `settings.db`, so no one
    /// write covers both. Every card write into a column lands with the
    /// column's own node in `work.db`, so the removal marks that node first
    /// ([`WorkGraph::mark_column_removal`]): a card write that read the node
    /// before the mark is refused when it lands, naming the column, and one
    /// that landed before it is seen by the read of the column's cards that
    /// follows, which refuses the removal and takes the mark off. Only then
    /// does the column go.
    ///
    /// # Errors
    /// [`BoardControlError::ColumnNotEmpty`] naming the cards, or as
    /// [`SettingsDb::board_column_remove`].
    pub async fn remove_column(&self, name: &str, by: &Author) -> Result<(), BoardControlError> {
        self.remove_column_after_read(name, by, || async {}).await
    }

    /// [`remove_column`](Self::remove_column), with `between` run after the
    /// first read of the column's cards and before the column's node is
    /// marked: where another writer's card can land unseen by that read.
    async fn remove_column_after_read<F, Fut>(
        &self,
        name: &str,
        by: &Author,
        between: F,
    ) -> Result<(), BoardControlError>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        let columns = board_columns(self.settings).await?;
        let declared = columns.get(name)?.uuid.clone();
        let not_empty = |held: BTreeMap<NodeId, String>| {
            let (ids, cards) = held.into_iter().unzip();
            BoardControlError::ColumnNotEmpty {
                column: columns.shown(name),
                cards,
                ids,
            }
        };
        let held = self.held_in(name).await?;
        if !held.is_empty() {
            return Err(not_empty(held));
        }
        between().await;
        let marked = self.work.mark_column_removal(name, &declared, by).await?;
        let arrived = self.held_in(name).await?;
        if !arrived.is_empty() {
            self.work.unmark_column_removal(&marked, by).await?;
            return Err(not_empty(arrived));
        }
        if let Err(refused) = self.settings.board_column_remove(name).await {
            self.work.unmark_column_removal(&marked, by).await?;
            return Err(refused.into());
        }
        Ok(())
    }

    /// Makes one change to the board's columns as `by` and returns every
    /// column after it, in display order.
    ///
    /// # Errors
    /// As the change's own [`SettingsDb`] call;
    /// [`BoardControlError::ColumnNotEmpty`] for a removal of a column that
    /// still holds cards.
    ///
    /// None of these changes tells the queue: `settings.db` alone changes, so no row
    /// is written and no line is sent, whichever way a column turns. What it hides or
    /// shows, reads go by at once, and a line waits for its assignee's next event or
    /// its serve's next look.
    pub async fn change_column(
        &self,
        change: &ColumnChange,
        by: &Author,
    ) -> Result<Vec<BoardColumnDecl>, BoardControlError> {
        let s = self.settings;
        match change {
            ColumnChange::Add { name, label } => {
                s.board_column_add(name, label.as_deref()).await?;
            }
            ColumnChange::Rename { name, label } => {
                s.board_column_rename(name, label.as_deref()).await?;
            }
            ColumnChange::Reorder { names } => {
                s.board_column_reorder(names).await?;
            }
            ColumnChange::Hide { name, hidden } => {
                s.board_column_set_hidden(name, *hidden).await?;
            }
            ColumnChange::Private { name, private } => {
                s.board_column_set_private(name, *private).await?;
            }
            ColumnChange::Colour { name, colour } => {
                s.board_column_set_colour(name, colour.as_deref()).await?;
            }
            ColumnChange::Remove { name } => self.remove_column(name, by).await?,
        }
        Ok(board_columns(s).await?.list)
    }

    /// Makes an agent's column change, only with the person's yes to exactly
    /// this change: `approved_by` names their answer to a question whose text
    /// names the change. One answer approves one change; using it is a line
    /// in that question's card's thread, written before the change, so a
    /// second use is refused even mid-way.
    ///
    /// # Errors
    /// [`BoardControlError::NotApproved`] naming what the approval lacks,
    /// [`BoardControlError::ApprovalUsed`], or as
    /// [`change_column`](Self::change_column), naming no card of a column that
    /// is the person's alone.
    pub async fn change_column_approved(
        &self,
        change: &ColumnChange,
        approved_by: &NodeId,
        by: &Author,
    ) -> Result<Vec<BoardColumnDecl>, BoardControlError> {
        let columns = board_columns(self.settings).await?;
        let wanted = change.wanted(&columns);
        self.claim_approval(
            Claim {
                change: "column change",
                done: "Changed the board's columns",
            },
            &wanted,
            &columns,
            approved_by,
            by,
        )
        .await?;
        let changed = self.change_column(change, by).await;
        if let (
            Err(BoardControlError::ColumnNotEmpty { column, .. }),
            ColumnChange::Remove { name },
        ) = (&changed, change)
        {
            let now = board_columns(self.settings).await?;
            if !Sight::of(Reader::Agent, &now).sees_place(Place::Card {
                column: Some(name.as_str()),
            }) {
                return Err(BoardControlError::ColumnNotEmpty {
                    column: column.clone(),
                    cards: Vec::new(),
                    ids: Vec::new(),
                });
            }
        }
        changed
    }

    /// Checks that `approved_by` is the person's yes to a question naming
    /// `wanted`, and spends it: a line in the question's card's thread, keyed
    /// by the answer, which a second claim of any kind finds and refuses.
    ///
    /// Only an agent claims, so an id it may not see reads as one that is not
    /// there, by the rule its other reads use, before any row is read: its kind,
    /// author, words and spending are all the person's until the card leaves
    /// their column. Named limit: an agent holding a yes given in a private
    /// column sees no such approval until the card moves, and may ask again. That
    /// yes stays unspent and works once the card has left.
    async fn claim_approval(
        &self,
        claim: Claim,
        wanted: &Wanted,
        columns: &BoardColumns,
        approved_by: &NodeId,
        by: &Author,
    ) -> Result<(), BoardControlError> {
        let refuse = |missing: String| BoardControlError::NotApproved {
            change: claim.change,
            approved_by: approved_by.clone(),
            missing,
            wanted: wanted.describe(),
        };
        let not_there = || refuse(format!("{approved_by} is not in work.db"));
        let at = self.work.high_water().await?;
        // Reading the decisions asks only the pin.
        let pin = self.work.recipient_items_head_at(Vec::new(), at).await?;
        let ahead = DecisionsAhead::read(self.work, &pin, self.settings).await?;
        if !Sight::of(Reader::Agent, columns)
            .sees_stored(self.work, &ahead, approved_by, at)
            .await?
        {
            return Err(not_there());
        }
        let answer = match self.work.node(approved_by).await {
            Ok(node) => node,
            Err(WorkError::Storage(hylla_storage::StorageError::NodeNotFound { .. })) => {
                return Err(not_there());
            }
            Err(e) => return Err(e.into()),
        };
        if answer.kind != WorkNodeKind::Answer {
            return Err(refuse(format!(
                "{approved_by} is a {}, not an answer",
                answer.kind.as_str()
            )));
        }
        if !answer.author.is_developer() {
            return Err(refuse(format!(
                "the answer {approved_by} was written by {}, not the person",
                answer.author.as_str()
            )));
        }
        if !says_yes(&answer.body) {
            return Err(refuse(format!(
                "the person's answer does not begin with yes; it says: {}",
                answer.body.trim()
            )));
        }
        let edges = self.work.edges_from(&answer.id).await?;
        let question_id = edges
            .iter()
            .find(|e| e.kind == crate::WorkEdgeKind::Answers)
            .map(|e| e.to.clone())
            .ok_or_else(|| refuse(format!("the answer {approved_by} answers no question")))?;
        let question = self.work.node(&question_id).await?;
        let asked = format!(
            "{}\n{}",
            question.title.as_deref().unwrap_or_default(),
            question.body
        );
        if let Some(unnamed) = wanted.unnamed_in(&asked) {
            return Err(refuse(format!(
                "the question it answers does not name {unnamed}"
            )));
        }
        let card = self
            .work
            .edges_from(&question.id)
            .await?
            .into_iter()
            .find(|e| e.kind == crate::WorkEdgeKind::On)
            .map(|e| e.to)
            .ok_or_else(|| WorkError::Corrupt {
                id: question.id.clone(),
                reason: "a question hangs on no card".to_owned(),
            })?;
        let answer_key = self.work.key_of(&answer.id).await?;
        // A yes spent before every kind shared one key left its line under the
        // column key, and is spent still.
        let legacy = self.work.id_for(
            WorkNodeKind::Comment,
            &format!("{LEGACY_COLUMN_APPROVAL}:{answer_key}"),
        )?;
        match self.work.node(&legacy).await {
            Ok(_) => {
                return Err(BoardControlError::ApprovalUsed {
                    change: claim.change,
                    answer: answer.id.clone(),
                    used_by: legacy,
                });
            }
            Err(WorkError::Storage(hylla_storage::StorageError::NodeNotFound { .. })) => {}
            Err(e) => return Err(e.into()),
        }
        // One key for every kind: two claims of the same yes race to create
        // the same line, and the store lets exactly one of them.
        let key = format!("{APPROVAL}:{answer_key}");
        let used_by = self.work.id_for(WorkNodeKind::Comment, &key)?;
        let claimed = self
            .work
            .entry_with_links(
                crate::NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key,
                    author: by.clone(),
                    body: format!(
                        "{}, as the person approved in [their answer](./ref/approval): {}.",
                        claim.done,
                        wanted.describe()
                    ),
                    to: Vec::new(),
                },
                &card,
                Vec::new(),
                crate::EntryMeta {
                    label: None,
                    notify: Some(false),
                },
                crate::ItemLinks {
                    links: vec![crate::NewLink {
                        key: "approval".to_owned(),
                        target: crate::NewLinkTarget::Comment(answer.id.clone()),
                    }],
                    ..Default::default()
                },
            )
            .await;
        match claimed {
            Ok(_) => Ok(()),
            Err(WorkError::AlreadyExists { .. }) => Err(BoardControlError::ApprovalUsed {
                change: claim.change,
                answer: answer.id.clone(),
                used_by,
            }),
            Err(e) => Err(e.into()),
        }
    }
}

/// The key prefix of the thread line that spends an answer, for every kind of
/// change alike.
const APPROVAL: &str = "approval";
/// The key prefix a spent column approval was once written under.
const LEGACY_COLUMN_APPROVAL: &str = "column-approval";

/// One kind of approved change, as its refusal and its thread line say it.
struct Claim {
    /// What was asked for, in the refusal's words.
    change: &'static str,
    /// The thread line's first words.
    done: &'static str,
}

/// One change to the board's columns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColumnChange {
    /// A new column after every other, showing `label`, else its name.
    Add {
        /// The id cards store.
        name: String,
        /// The words the board shows.
        label: Option<String>,
    },
    /// New words for a column; `None` shows its name.
    Rename {
        /// The column.
        name: String,
        /// The words the board shows.
        label: Option<String>,
    },
    /// Every column, once each, in its new order.
    Reorder {
        /// Column names, first to last.
        names: Vec<String>,
    },
    /// Hides a column, or shows it again.
    Hide {
        /// The column.
        name: String,
        /// `true` hides it.
        hidden: bool,
    },
    /// Makes a column the person's alone, or open to agents again.
    Private {
        /// The column.
        name: String,
        /// `true` makes it the person's alone.
        private: bool,
    },
    /// Gives a column one of the board's colours, or none.
    Colour {
        /// The column.
        name: String,
        /// The colour; `None` for none.
        colour: Option<String>,
    },
    /// Removes a column that holds no card.
    Remove {
        /// The column.
        name: String,
    },
}

impl ColumnChange {
    /// What a question must name for the person's answer to approve this
    /// change: its kind, then the columns and words it sets, in order.
    fn wanted(&self, columns: &BoardColumns) -> Wanted {
        let column = |name: &str| -> Vec<String> {
            let mut ways = vec![name.to_owned()];
            if let Some(label) = columns
                .list()
                .iter()
                .find(|c| c.name == name)
                .and_then(|c| c.label.clone())
            {
                ways.push(label);
            }
            ways
        };
        let words = |w: &Option<String>| w.iter().map(|w| vec![w.clone()]).collect::<Vec<_>>();
        let (kind, mut phrases) = match self {
            Self::Add { name, .. } => ("add", vec![vec![name.clone()]]),
            Self::Rename { name, .. } => ("rename", vec![column(name)]),
            Self::Reorder { names } => ("reorder", names.iter().map(|n| column(n)).collect()),
            Self::Hide { name, hidden } => {
                (if *hidden { "hide" } else { "show" }, vec![column(name)])
            }
            Self::Private { name, private } => (
                if *private { "private" } else { "open" },
                vec![column(name)],
            ),
            Self::Colour { name, .. } => ("colour", vec![column(name)]),
            Self::Remove { name } => ("remove", vec![column(name)]),
        };
        match self {
            Self::Add { label, .. } | Self::Rename { label, .. } => phrases.extend(words(label)),
            Self::Colour { colour, .. } => phrases.extend(words(colour)),
            _ => {}
        }
        Wanted { kind, phrases }
    }
}

/// The words a question must hold to approve one column change: the kind of
/// change, then each column or value, every one in some accepted wording.
struct Wanted {
    kind: &'static str,
    /// In order; each entry lists the wordings any one of which will do.
    phrases: Vec<Vec<String>>,
}

impl Wanted {
    fn describe(&self) -> String {
        let named: Vec<String> = self
            .phrases
            .iter()
            .map(|ways| format!("“{}”", ways[0]))
            .collect();
        format!("“{}” then {}", self.kind, named.join(", "))
    }

    /// The first word or phrase `text` does not name, in order, or `None`
    /// when it names them all.
    fn unnamed_in(&self, text: &str) -> Option<String> {
        let tokens = words_of(text);
        let mut from = match find_phrase(&tokens, &words_of(self.kind), 0) {
            Some(at) => at,
            None => return Some(format!("the change “{}”", self.kind)),
        };
        for ways in &self.phrases {
            let found = ways
                .iter()
                .filter_map(|w| find_phrase(&tokens, &words_of(w), from))
                .min();
            match found {
                Some(at) => from = at,
                None => return Some(format!("“{}”", ways[0])),
            }
        }
        None
    }
}

/// `text` as lower-case words; `_` and `-` stay inside a word, so a column
/// id such as `waiting_on_human` is one word.
fn words_of(text: &str) -> Vec<String> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-'))
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Where `phrase` ends in `tokens`, searching from `from`: the index after
/// its last word, so the next phrase is looked for after it.
fn find_phrase(tokens: &[String], phrase: &[String], from: usize) -> Option<usize> {
    if phrase.is_empty() {
        return Some(from);
    }
    (from..tokens.len())
        .find(|&i| tokens.get(i..i + phrase.len()) == Some(phrase))
        .map(|i| i + phrase.len())
}

/// Whether an answer is a yes: once trimmed, it begins with the word “yes”, in
/// any case. Anything else is not an approval, so a denial and its reason go
/// back to the asker instead. “Yesterday” is not a yes.
fn says_yes(answer: &str) -> bool {
    let text = answer.trim();
    let Some(first) = text.get(..3) else {
        return false;
    };
    first.eq_ignore_ascii_case("yes")
        && text[3..]
            .chars()
            .next()
            .is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == '-'))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::NewCard;

    async fn stores() -> (WorkGraph, SettingsDb) {
        let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory_as(
            hylla_storage_sqlite::StoreRole::Work,
        )
        .await
        .expect("open work.db");
        let work = WorkGraph::from_storage(Arc::new(storage))
            .await
            .expect("schema");
        let settings = SettingsDb::open_in_memory().await.expect("settings.db");
        settings
            .board_column_add("spare", Some("Spare"))
            .await
            .expect("add spare");
        (work, settings)
    }

    #[tokio::test]
    async fn a_persons_text_edit_only_drops_the_last_reference() {
        let (work, settings) = stores().await;
        let board = Board::new(&work, &settings);
        let columns = board_columns(&settings).await.unwrap().declared().unwrap();
        let person = Author::new(crate::DEVELOPER).unwrap();
        let limits = WorkLimits {
            title_max_chars: 80,
            body_max_chars: 500,
            key_max_chars: 50,
        };
        let card = |key: String, body: &str| NewCard {
            key,
            author: person.clone(),
            title: "Plan".into(),
            column: "spare".into(),
            body: body.into(),
            to: vec![],
        };
        let target = work
            .create_card(card("open".into(), "Task"), &columns)
            .await
            .unwrap();
        let cases = [
            (
                "[A](./ref/a) [B](./ref/b) [C](./ref/c)",
                "[C](./ref/c) [A](./ref/a)",
                vec!["a", "b", "c"],
                vec!["a", "c"],
                vec!["b"],
            ),
            (
                "[A](./ref/a) [again](./ref/a)",
                "[again](./ref/a)",
                vec!["a", "pin"],
                vec!["a", "pin"],
                vec![],
            ),
            (
                "[old](./ref/old)",
                "Edit [old](./ref/old)",
                vec!["pin"],
                vec!["pin"],
                vec![],
            ),
            (
                "[B](./ref/b) [A](./ref/a)",
                "`[A](./ref/a)`",
                vec!["b", "pin", "a"],
                vec!["pin"],
                vec!["b", "a"],
            ),
        ];
        for (index, (old, new, keys, kept, dropped)) in cases.into_iter().enumerate() {
            let mut links = crate::ItemLinks::none();
            links.links = keys
                .into_iter()
                .map(|key| crate::NewLink {
                    key: key.into(),
                    target: crate::NewLinkTarget::Card(target.id.clone()),
                })
                .collect();
            let (before, _) = work
                .create_card_with_links(card(format!("case-{index}"), old), &columns, vec![], links)
                .await
                .unwrap();
            let (after, removed) = board
                .edit_outcome(&before, &person, None, Some(new.into()), &limits)
                .await
                .unwrap();
            assert_eq!(
                after
                    .links
                    .iter()
                    .map(|l| l.key.as_str())
                    .collect::<Vec<_>>(),
                kept
            );
            let history = board.history(&before.id).await.unwrap();
            assert_eq!(history.len(), 2);
            assert_eq!(history[0].node.links, before.links);
            assert_eq!(history[1].node.links, after.links);
            assert_eq!(history[1].node.body, new);
            assert!(
                board
                    .edit(&before, &person, None, Some("stale".into()), &limits)
                    .await
                    .is_err()
            );
            assert_eq!(removed, dropped);
        }
        let made = work
            .create_card(card("unknown".into(), "Plain"), &columns)
            .await
            .unwrap();
        let error = board
            .edit(
                &made,
                &person,
                None,
                Some("[new](./ref/missing)".into()),
                &limits,
            )
            .await
            .unwrap_err();
        assert!(error.to_string().contains("missing"));
        assert_eq!(board.history(&made.id).await.unwrap().len(), 1);
    }

    // Frozen subset of f95751166's payload and strict action reader. Do not use
    // Payload or BoardChange here: a new action must fail this old reader.
    #[derive(serde::Deserialize, serde::Serialize, PartialEq, Debug)]
    struct OldPayload {
        uuid: uuid::Uuid,
        author: String,
        body: String,
        title: Option<String>,
        column: Option<String>,
        #[serde(default)]
        editors: Vec<String>,
        change: Option<OldChange>,
    }

    #[derive(serde::Deserialize, serde::Serialize, PartialEq, Debug)]
    #[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
    enum OldChange {
        Editors {
            #[serde(default, skip_serializing_if = "Vec::is_empty")]
            added: Vec<String>,
            #[serde(default, skip_serializing_if = "Vec::is_empty")]
            removed: Vec<String>,
        },
    }

    #[tokio::test]
    async fn project_owned_bytes_read_with_the_pre_adoption_shape() {
        const CARD: &[u8] = br#"{"uuid":"00000000-0000-4000-8000-000000000001","author":"developer","body":"Terms","title":"Glossary","column":"spare","project_owned":true}"#;
        const LINE: &[u8] = br#"{"uuid":"00000000-0000-4000-8000-000000000002","author":"developer","body":"Made this card the project's. Its maker is now system.","change":{"action":"editors","removed":["scribe"]}}"#;
        let (work, settings) = stores().await;
        let board = Board::new(&work, &settings);
        let made = work
            .create_card(
                NewCard {
                    key: "terms".into(),
                    author: orchestrator(),
                    title: "Glossary".into(),
                    column: "spare".into(),
                    body: "Terms".into(),
                    to: vec![],
                },
                &board_columns(&settings).await.unwrap().declared().unwrap(),
            )
            .await
            .unwrap();
        let named = board
            .set_editors(&made, &orchestrator(), vec!["scribe".into()])
            .await
            .unwrap();
        let adopted = board
            .make_project_owned(&named, &Author::new("developer").unwrap())
            .await
            .unwrap();
        let head = work.head().await.unwrap();
        let line = head
            .sources_into(&made.id, crate::WorkEdgeKind::On)
            .into_iter()
            .map(|id| head.node(&id).unwrap())
            .find(|node| node.author.is_developer())
            .unwrap();
        for (node, fixture) in [(&adopted, CARD), (&line, LINE)] {
            let bytes = work
                .storage()
                .get_node(&work.scope, &node.id)
                .await
                .unwrap()
                .core
                .content
                .unwrap();
            let actual: OldPayload =
                serde_json::from_str(&bytes).expect("old reader accepts stored bytes");
            let mut expected: OldPayload = serde_json::from_slice(fixture).unwrap();
            expected.uuid = node.uuid;
            assert_eq!(actual, expected);
            if node.id == made.id {
                assert!(bytes.contains(r#""project_owned":true"#));
                let rewritten = serde_json::to_string(&actual).unwrap();
                assert!(!rewritten.contains("project_owned"));
                assert!(
                    !serde_json::from_str::<crate::Payload>(&rewritten)
                        .unwrap()
                        .project_owned
                );
            }
        }
    }

    fn orchestrator() -> Author {
        Author::new("orchestrator").expect("author")
    }

    /// The removal's first read finds the column empty; a card then lands in
    /// it through a write that checked the column itself, which was still
    /// there; then the column goes. The read after the removal is all that
    /// sees the card, so the removal is refused naming it and the column
    /// stays. Taking that read away leaves the card in a column the board no
    /// longer has, and this test red.
    #[tokio::test]
    async fn a_card_landing_between_the_removals_read_and_its_delete_refuses_it() {
        for by_move in [false, true] {
            let (work, settings) = stores().await;
            let board = Board::new(&work, &settings);
            let waiting = if by_move {
                let columns = board_columns(&settings).await.expect("columns");
                Some(
                    work.create_card(
                        NewCard {
                            key: "mover".into(),
                            author: orchestrator(),
                            title: "The mover".into(),
                            column: "backlog".into(),
                            body: String::new(),
                            to: Vec::new(),
                        },
                        &columns.declared().expect("declared"),
                    )
                    .await
                    .expect("card"),
                )
            } else {
                None
            };
            let landed = std::sync::Mutex::new(None);
            let result = board
                .remove_column_after_read("spare", &orchestrator(), || async {
                    let card = match &waiting {
                        Some(card) => board
                            .place(card, &orchestrator(), "spare", None)
                            .await
                            .expect("the move checks the column, still there"),
                        None => {
                            let columns = board_columns(&settings).await.expect("columns");
                            work.create_card(
                                NewCard {
                                    key: "arrival".into(),
                                    author: orchestrator(),
                                    title: "The arrival".into(),
                                    column: "spare".into(),
                                    body: String::new(),
                                    to: Vec::new(),
                                },
                                &columns.declared().expect("declared"),
                            )
                            .await
                            .expect("the create checks the column, still there")
                        }
                    };
                    *landed.lock().expect("landed") = Some(card);
                })
                .await;
            let card = landed
                .lock()
                .expect("landed")
                .take()
                .expect("a card landed");
            match result {
                Err(BoardControlError::ColumnNotEmpty { column, cards, ids }) => {
                    assert_eq!(column, "Spare", "the column as the board shows it");
                    assert_eq!(ids, vec![card.id.clone()], "by_move {by_move}");
                    let title = card.title.clone().expect("title");
                    assert!(cards[0].contains(&title), "names the card: {cards:?}");
                }
                other => panic!("by_move {by_move}: the removal answered {other:?}"),
            }
            let now = board_columns(&settings).await.expect("columns");
            assert!(
                now.get("spare").is_ok(),
                "by_move {by_move}: the card's column is gone"
            );
            assert_eq!(
                work.node(&card.id).await.expect("card").column.as_deref(),
                Some("spare")
            );
            // The refused removal took its mark off: the column takes cards.
            let columns = board_columns(&settings).await.expect("columns");
            work.create_card(
                NewCard {
                    key: "after".into(),
                    author: orchestrator(),
                    title: "After".into(),
                    column: "spare".into(),
                    body: String::new(),
                    to: Vec::new(),
                },
                &columns.declared().expect("declared"),
            )
            .await
            .expect("the column takes cards again");
        }
    }

    /// A card write that read the column's node before a removal marked it,
    /// and lands after the removal went, is refused naming the column: the
    /// removal's answer stands and no card sits in a column the board no
    /// longer has. Both a create and a move. Writing without the column's
    /// node lets the card land in the removed column, and this test red.
    #[tokio::test]
    async fn a_card_write_that_read_the_column_before_its_removal_is_refused() {
        for by_move in [false, true] {
            let (work, settings) = stores().await;
            let board = Board::new(&work, &settings);
            let declared = board_columns(&settings)
                .await
                .expect("columns")
                .declared()
                .expect("declared");
            let card = |key: &str, column: &str| NewCard {
                key: key.into(),
                author: orchestrator(),
                title: format!("The {key}"),
                column: column.into(),
                body: String::new(),
                to: Vec::new(),
            };
            let mover = if by_move {
                Some(
                    work.create_card(card("mover", "backlog"), &declared)
                        .await
                        .expect("a card to move"),
                )
            } else {
                None
            };
            // The writer reads the column first, as every card write does.
            let read = work
                .column_guard("spare", &declared)
                .await
                .expect("the column is open");
            board
                .remove_column("spare", &orchestrator())
                .await
                .expect("no card is in it yet, so it goes");
            let refused = match &mover {
                None => work
                    .create_card_read_at(card("arrival", "spare"), &declared, read)
                    .await
                    .expect_err("the column went"),
                Some(mover) => work
                    .change_card_read_at(
                        mover,
                        CardChange {
                            column: Some("spare".into()),
                            ..CardChange::default()
                        },
                        Vec::new(),
                        ChangeLine {
                            author: orchestrator(),
                            body: "Moved from backlog to Spare.".into(),
                            change: BoardChange::Moved {
                                from: "backlog".into(),
                                to: "spare".into(),
                                position: None,
                                revealed: false,
                                concealed: false,
                            },
                            to: Vec::new(),
                        },
                        &declared,
                        Some(read),
                        (Vec::new(), Vec::new()),
                    )
                    .await
                    .expect_err("the column went"),
            };
            assert!(
                matches!(&refused, WorkError::ColumnGoing { column } if column == "spare"),
                "by_move {by_move}: {refused:?}"
            );
            assert!(
                board_columns(&settings)
                    .await
                    .expect("columns")
                    .get("spare")
                    .is_err(),
                "by_move {by_move}: the removal stands"
            );
            let order = board_order(&work).await.expect("order");
            assert!(
                !order.columns.contains_key("spare"),
                "by_move {by_move}: a card sits in the removed column: {:?}",
                order.columns
            );
        }
    }

    /// The same race over a column that has held a card, so its node exists
    /// when the writer reads it: the write lands anchored on that read, and
    /// the removal's mark moved the node past it. The anchor alone refuses
    /// the write; taking the storage gate on it away lets the card land in
    /// the removed column, and this test red.
    #[tokio::test]
    async fn a_card_write_anchored_on_a_column_node_that_a_removal_marked_is_refused() {
        for by_move in [false, true] {
            let (work, settings) = stores().await;
            let board = Board::new(&work, &settings);
            let declared = board_columns(&settings)
                .await
                .expect("columns")
                .declared()
                .expect("declared");
            let card = |key: &str, column: &str| NewCard {
                key: key.into(),
                author: orchestrator(),
                title: format!("The {key}"),
                column: column.into(),
                body: String::new(),
                to: Vec::new(),
            };
            // Give the column its node: one card in, then out again.
            let first = work
                .create_card(card("first", "spare"), &declared)
                .await
                .expect("first card into spare");
            board
                .place(&first, &orchestrator(), "backlog", None)
                .await
                .expect("move it out");
            let mover = work
                .create_card(card("mover", "backlog"), &declared)
                .await
                .expect("mover");
            let read = work
                .column_guard("spare", &declared)
                .await
                .expect("the column is open");
            assert!(read.read.is_some(), "the column's node exists");
            board
                .remove_column("spare", &orchestrator())
                .await
                .expect("empty, so it goes");
            let refused = if by_move {
                work.change_card_read_at(
                    &mover,
                    CardChange {
                        column: Some("spare".into()),
                        ..CardChange::default()
                    },
                    Vec::new(),
                    ChangeLine {
                        author: orchestrator(),
                        body: "Moved from backlog to Spare.".into(),
                        change: BoardChange::Moved {
                            from: "backlog".into(),
                            to: "spare".into(),
                            position: None,
                            revealed: false,
                            concealed: false,
                        },
                        to: Vec::new(),
                    },
                    &declared,
                    Some(read),
                    (Vec::new(), Vec::new()),
                )
                .await
                .map(|_| ())
            } else {
                work.create_card_read_at(card("arrival", "spare"), &declared, read)
                    .await
                    .map(|_| ())
            };
            let order = board_order(&work).await.expect("order");
            assert!(
                matches!(&refused, Err(WorkError::ColumnGoing { column }) if column == "spare"),
                "by_move {by_move}: {refused:?}; order {:?}",
                order.columns
            );
            assert!(
                !order.columns.contains_key("spare"),
                "by_move {by_move}: a card sits in the removed column: {:?}",
                order.columns
            );
        }
    }

    #[test]
    fn an_approval_begins_with_yes_after_trimming_in_any_case() {
        for yes in [
            "yes",
            "Yes",
            "YES!",
            "  yes  ",
            "Yes, go ahead.",
            "yes\nbut ask first",
        ] {
            assert!(says_yes(yes), "{yes:?} is a yes");
        }
        for not in [
            "",
            "no",
            "No, keep it",
            "yesterday was better",
            "yes-man",
            "\"yes\"",
            "- yes",
            "ok yes",
            "y",
            "ye",
        ] {
            assert!(!says_yes(not), "{not:?} is not a yes");
        }
    }

    /// A rival write to a row the move hands over, landing after the move read the
    /// queue, makes the move build its finish again: it lands once, over the rival.
    /// Red: in `land_move`, return a drift on a duty instead of building again.
    #[tokio::test]
    async fn an_assignees_move_builds_its_finish_again_past_a_rival_row_write() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut cascade = hylla_config::Cascade::new();
        for definition in [
            hylla_config::STORAGE_WRITE_DEFAULTS_TOML,
            hylla_config::WORK_LIMITS_DEFAULTS_TOML,
        ] {
            cascade.push(hylla_config::Layer::defaults(definition).expect("definition"));
        }
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
        let work = WorkGraph::open_at(&path, &cascade).await.expect("work.db");
        let settings = SettingsDb::open(path.with_file_name("settings.db"))
            .await
            .expect("settings.db");
        settings
            .seed_default_board_queue()
            .await
            .expect("the queue");
        let limits = WorkLimits::resolve(&cascade).expect("limits");
        let queue = hylla_settings::shipped_board_queue().expect("the seed");
        let names = settings.board_names().await.expect("names");
        let sight = Sight::new(Reader::Agent, BTreeSet::new());
        let columns = board_columns(&settings).await.expect("columns");
        let settled = board_settled(&settings).await.expect("settled");
        let rules = QueueRules {
            queue: &queue,
            sight: &sight,
            names: &names,
            columns: &columns,
            settled: &settled,
        };
        let state = |means| {
            queue
                .states
                .iter()
                .find(|state| state.means == means)
                .expect("declared")
                .name
                .clone()
        };
        let declared = board_columns(&settings)
            .await
            .expect("columns")
            .declared()
            .expect("declared");
        let card = |key: &str| NewCard {
            key: key.into(),
            author: orchestrator(),
            title: key.into(),
            column: "ready".into(),
            body: String::new(),
            to: Vec::new(),
        };
        let a = work.create_card(card("a"), &declared).await.expect("a");
        let b = work.create_card(card("b"), &declared).await.expect("b");
        let set =
            |on: &NodeId, who: &str, rank: u32, blocked_by: Vec<NodeId>| crate::AssignmentSet {
                card: on.clone(),
                duty: None,
                owner: Some("orch".into()),
                assignee: Some(who.into()),
                rank: Some(rank),
                state: state(hylla_settings::QueueStateMeans::Waiting),
                blocked_by,
                scope: "scope".into(),
                author: Author::new("orch").expect("author"),
            };
        let known = ["b-an1".to_owned(), "b-an2".to_owned()];
        let r1 = work
            .assignment_set(
                set(&a.id, "b-an1", 1, Vec::new()),
                None,
                rules,
                &known,
                &limits,
            )
            .await
            .expect("r1");
        let r1 = work
            .assignment_report(
                "b-an1",
                &r1.id,
                r1.version,
                &state(hylla_settings::QueueStateMeans::Active),
                None,
                rules,
                &limits,
            )
            .await
            .expect("started");
        let r2 = work
            .assignment_set(
                set(&b.id, "b-an2", 1, vec![r1.id.clone()]),
                None,
                rules,
                &known,
                &limits,
            )
            .await
            .expect("r2");
        let me = Author::new("b-an1").expect("author");
        let board = Board::new(&work, &settings);
        let (graph, set, known, limits, rival_on, blocker) =
            (&work, &set, &known, &limits, &b.id, &r1.id);
        let moved = board
            .place_outcome_after_read(&a, &me, Some(&me), "done", None, || async move {
                graph
                    .assignment_set(
                        set(rival_on, "b-an2", 2, vec![blocker.clone()]),
                        Some(r2.version),
                        rules,
                        known,
                        limits,
                    )
                    .await
                    .expect("the rival lands");
            })
            .await
            .expect("moved past the rival");
        assert_eq!(moved.finished, vec![r1.id.clone()]);
        let finished = work
            .assignment(&a.id, None)
            .await
            .expect("read")
            .expect("r1");
        assert_eq!(
            finished.record.state,
            state(hylla_settings::QueueStateMeans::Finished)
        );
        let freed = work
            .assignment(&b.id, None)
            .await
            .expect("read")
            .expect("r2");
        assert_eq!(freed.record.rank, Some(2), "the rival stands");
        assert!(freed.record.offer.is_some(), "handed over, once rebuilt");
    }

    /// A card under a ticket that changes after the ticket's move read it fails only the
    /// move of the cards under the ticket: the ticket moves alone, no card under it moves,
    /// and the outcome says why they stayed.
    /// Red: in `land_move`, delete the `Err(other) if joined == Joined::Enter` arm.
    #[tokio::test]
    async fn a_card_under_a_ticket_changed_meanwhile_leaves_the_ticket_moved_alone() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut cascade = hylla_config::Cascade::new();
        for definition in [
            hylla_config::STORAGE_WRITE_DEFAULTS_TOML,
            hylla_config::WORK_LIMITS_DEFAULTS_TOML,
        ] {
            cascade.push(hylla_config::Layer::defaults(definition).expect("definition"));
        }
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
        let work = WorkGraph::open_at(&path, &cascade).await.expect("work.db");
        let settings = SettingsDb::open(path.with_file_name("settings.db"))
            .await
            .expect("settings.db");
        settings
            .seed_default_board_queue()
            .await
            .expect("the queue");
        let limits = WorkLimits::resolve(&cascade).expect("limits");
        let queue = hylla_settings::shipped_board_queue().expect("the seed");
        let names = settings.board_names().await.expect("names");
        let sight = Sight::new(Reader::Agent, BTreeSet::new());
        let columns = board_columns(&settings).await.expect("columns");
        let settled = board_settled(&settings).await.expect("settled");
        let rules = QueueRules {
            queue: &queue,
            sight: &sight,
            names: &names,
            columns: &columns,
            settled: &settled,
        };
        let declared = columns.declared().expect("declared");
        let card = |key: &str| NewCard {
            key: key.into(),
            author: orchestrator(),
            title: key.into(),
            column: "backlog".into(),
            body: "body".into(),
            to: Vec::new(),
        };
        let ticket = work
            .create_card(card("ticket"), &declared)
            .await
            .expect("ticket");
        let under = work
            .create_card_referencing(
                card("under"),
                &declared,
                &limits,
                Vec::new(),
                &[],
                Some(&ticket.id),
            )
            .await
            .expect("under");
        work.assignment_set(
            crate::AssignmentSet {
                card: under.id.clone(),
                duty: None,
                owner: Some("orch".into()),
                assignee: Some("b-an1".into()),
                rank: Some(1),
                state: queue.states[0].name.clone(),
                blocked_by: Vec::new(),
                scope: "scope".into(),
                author: Author::new("orch").expect("author"),
            },
            None,
            rules,
            &["b-an1".to_owned()],
            &limits,
        )
        .await
        .expect("the row");
        let board = Board::new(&work, &settings);
        let (graph, rival, into) = (&work, &under, &declared);
        let moved = board
            .place_outcome_after_read(
                &ticket,
                &orchestrator(),
                None,
                "running",
                None,
                || async move {
                    graph
                        .move_card(rival, orchestrator(), "ready", into)
                        .await
                        .expect("the rival lands");
                },
            )
            .await
            .expect("the ticket moves");
        assert_eq!(moved.card.column.as_deref(), Some("running"));
        assert!(moved.entered.is_empty(), "{:?}", moved.entered);
        let warned = moved.queue_warning.expect("a warning");
        assert!(warned.contains("stayed where they are"), "{warned}");
        let now = work.node(&under.id).await.expect("under");
        assert_eq!(
            now.column.as_deref(),
            Some("ready"),
            "where the rival put it"
        );
        assert_eq!(now.author, orchestrator(), "the queue wrote nothing on it");
    }

    /// The stack each worker of the app's runtime gets: tokio's default.
    const WORKER_STACK: usize = 2 * 1024 * 1024;

    /// A nested card's move, and a ticket's move into the queue's declared column with a free
    /// card under it, each fit a worker's stack. This crate's tests build at opt-level 1, whose
    /// frames are several times smaller than an unoptimised build's, so this fails only when
    /// these chains grow many times over; the app crate's
    /// `each_deep_card_write_fits_a_worker_stack` measures them with the app's own frames.
    #[test]
    fn a_nested_move_and_a_move_into_running_fit_a_worker_stack() {
        std::thread::Builder::new()
            .stack_size(WORKER_STACK)
            .spawn(|| {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("a runtime")
                    .block_on(nested_and_entering_moves());
            })
            .expect("the moves' thread")
            .join()
            .expect("the moves land");
    }

    /// The two moves [`a_nested_move_and_a_move_into_running_fit_a_worker_stack`] runs, each
    /// checked to have taken its path.
    async fn nested_and_entering_moves() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut cascade = hylla_config::Cascade::new();
        for definition in [
            hylla_config::STORAGE_WRITE_DEFAULTS_TOML,
            hylla_config::WORK_LIMITS_DEFAULTS_TOML,
        ] {
            cascade.push(hylla_config::Layer::defaults(definition).expect("definition"));
        }
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
        let work = WorkGraph::open_at(&path, &cascade).await.expect("work.db");
        let settings = SettingsDb::open(path.with_file_name("settings.db"))
            .await
            .expect("settings.db");
        settings
            .seed_default_board_queue()
            .await
            .expect("the queue");
        let limits = WorkLimits::resolve(&cascade).expect("limits");
        let queue = hylla_settings::shipped_board_queue().expect("the seed");
        let names = settings.board_names().await.expect("names");
        let sight = Sight::new(Reader::Agent, BTreeSet::new());
        let columns = board_columns(&settings).await.expect("columns");
        let settled = board_settled(&settings).await.expect("settled");
        let declared = columns.declared().expect("declared");
        let card = |key: &str, column: &str| NewCard {
            key: key.into(),
            author: orchestrator(),
            title: key.into(),
            column: column.into(),
            body: "body".into(),
            to: Vec::new(),
        };
        let board = Board::new(&work, &settings);

        // A card with a parent above it and a card under it moves alone.
        let parent = work
            .create_card(card("parent", "ready"), &declared)
            .await
            .expect("parent");
        let child = work
            .create_card_referencing(
                card("child", "ready"),
                &declared,
                &limits,
                Vec::new(),
                &[],
                Some(&parent.id),
            )
            .await
            .expect("child");
        work.create_card_referencing(
            card("grandchild", "backlog"),
            &declared,
            &limits,
            Vec::new(),
            &[],
            Some(&child.id),
        )
        .await
        .expect("grandchild");
        let moved = board
            .place_outcome(&child, &orchestrator(), "backlog", None)
            .await
            .expect("the nested card moves");
        assert_eq!(moved.card.column.as_deref(), Some("backlog"));

        // A ticket entering the queue's column takes its free card in the same write.
        let ticket = work
            .create_card(card("ticket", "backlog"), &declared)
            .await
            .expect("ticket");
        let free = work
            .create_card_referencing(
                card("free", "backlog"),
                &declared,
                &limits,
                Vec::new(),
                &[],
                Some(&ticket.id),
            )
            .await
            .expect("free");
        work.assignment_set(
            crate::AssignmentSet {
                card: free.id.clone(),
                duty: None,
                owner: Some("orch".into()),
                assignee: Some("b-an1".into()),
                rank: Some(1),
                state: queue.states[0].name.clone(),
                blocked_by: Vec::new(),
                scope: "scope".into(),
                author: Author::new("orch").expect("author"),
            },
            None,
            QueueRules {
                queue: &queue,
                sight: &sight,
                names: &names,
                columns: &columns,
                settled: &settled,
            },
            &["b-an1".to_owned()],
            &limits,
        )
        .await
        .expect("the free card's row");
        let into = queue.moves_into.clone().expect("the queue's column");
        let moved = board
            .place_outcome(&ticket, &orchestrator(), &into, None)
            .await
            .expect("the ticket moves");
        assert_eq!(moved.entered, vec![free.id.clone()], "{moved:?}");
    }
}
