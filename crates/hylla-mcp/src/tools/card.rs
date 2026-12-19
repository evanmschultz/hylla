//! Kanban card tools over the work graph: `hylla_card_ask` and
//! `hylla_card_batch` for a card-pinned agent; `hylla_board_get`,
//! `hylla_board_columns`, `hylla_board_column_change`, `hylla_card_create`,
//! `hylla_card_move`, `hylla_card_pin`, `hylla_card_edit`, `hylla_card_patch`,
//! `hylla_card_style`,
//! `hylla_card_reparent`, `hylla_card_history`, `hylla_card_{archive,unarchive}`,
//! `hylla_card_delete`, `hylla_board_purge_archived`, `hylla_card_attach`,
//! `hylla_question_{ask,answer}`, `hylla_assignment_set`, `hylla_board_holes`,
//! `hylla_board_queue` and `hylla_board_batch` for the orchestrator;
//! `hylla_card_{get,comment,outcome}`, `hylla_board_entry_get`,
//! `hylla_card_children` and `hylla_card_outline` for both;
//! `hylla_board_pending`, `hylla_card_ack_batch` and `hylla_card_ack` for any serve started with `--board-channel`, which records
//! that its author read an item a channel event brought; and `hylla_board_next`,
//! `hylla_board_available` and `hylla_assignment_report` for such a serve when
//! no card pins it, which act only as that author.
//!
//! Every change to a card's place, pin, archive, parent, text or look goes through
//! [`Board`](hylla_work::Board), so it writes the line every surface writes. That line is the
//! card's history: an agent reads it with `hylla_card_history`, never in a thread or a search
//! ([`is_board_change`](hylla_work::WorkNode::is_board_change)). A column whose cards are the
//! person's alone is not an agent's: its
//! cards read as absent, and no agent puts a card there.
//!
//! No tool here writes as the person: they write in the app, on the phone or
//! with the command line, so an agent's write never passes for theirs. A
//! change to the person's columns needs their yes to exactly that change.
//!
//! Every tool that names a card asks [`reach`](crate::tools::card::reach) whether the caller reaches it,
//! whether it comes as its own tool or as an item of `hylla_board_batch`: a
//! card named directly, a new card's parent, and the card a question being
//! answered hangs on. So a rule placed in [`reach`](crate::tools::card::reach) binds every one of them.
//! The orchestrator-only tools still refuse a pinned serve first, and the
//! agent-only ones refuse an unpinned serve first; [`reach`](crate::tools::card::reach) decides the card.
//!
//! A card entering a column declared `needs_human` asks the developer once: it
//! raises an ordinary question about itself on itself and pushes it, so it is
//! answered, listed and announced exactly as any question to him is. Which
//! columns do that is the declaration's, never a name here.
//!
//! A comment anyone but the developer writes is pushed to him the same way,
//! unless its card is archived: no board shows that card, so a tap would find
//! nothing. The orchestrator may send one as an escalation, which also puts
//! its card back on top of the board.
//!
//! A batch checks every item against the board as the earlier items will leave
//! it before writing any, then writes in order under one audit row per item.
//!
//! A card leaves the board two ways. Archive hides it from the default board
//! read and changes nothing else. Delete closes the card and its whole thread,
//! questions and answers included, so no board read returns them; their
//! history stays readable at earlier snapshots.
//!
//! The orchestrator-only tools name their target `card_key`, never `card_id`:
//! the lagom gate treats any tool declaring `card_id` as one needing a card
//! pin, which an orchestrator ceiling never carries.
//!
//! The card and the author are PINNED: lagom injects `card_id` and `agent_id`
//! as fixed arguments, and the serve that hosts the agent carries the same pair
//! as its [`CardPin`](crate::tools::card::CardPin). The server compares every call against its own pin, so an
//! argument that slipped past the proxy still cannot write as another agent or
//! onto another card.

use std::collections::{BTreeSet, HashMap};

use hylla_model::{NodeId, Snapshot};
use hylla_work::settings_request::DecisionsAhead;
use hylla_work::{
    Author, Board, BoardChange, BoardControlError, CorpusRef, CorpusTarget, EntryMeta, NewCard,
    NewQuestion, NewWorkNode, Place, Reader, SendTerms, Sight, Subject, WorkEdgeKind, WorkError,
    WorkGraph, WorkHead, WorkLimits, WorkNode, WorkNodeKind,
};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;

#[path = "card_units.rs"]
mod units;
use units::UnitRefusal as _;

/// The card and agent one serve is pinned to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardPin {
    card_id: String,
    agent_id: String,
}

/// A card pin that cannot be built.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CardPinError {
    /// One half of the pair was supplied without the other; a card with no
    /// author, or an author with no card, pins nothing an agent cannot forge.
    #[error("partial card pin: {missing} is missing; card_id and agent_id pin together")]
    Partial {
        /// The absent half.
        missing: &'static str,
    },
    /// A supplied half was blank.
    #[error("card pin {field} must not be blank")]
    Blank {
        /// The blank half.
        field: &'static str,
    },
}

impl CardPin {
    /// All-or-none: both halves bind, neither leaves the serve unpinned.
    ///
    /// # Errors
    /// [`CardPinError`] on a partial or blank pair.
    pub fn from_optional_parts(
        card_id: Option<String>,
        agent_id: Option<String>,
    ) -> Result<Option<Self>, CardPinError> {
        match (card_id, agent_id) {
            (None, None) => Ok(None),
            (Some(_), None) => Err(CardPinError::Partial {
                missing: "agent_id",
            }),
            (None, Some(_)) => Err(CardPinError::Partial { missing: "card_id" }),
            (Some(card_id), Some(agent_id)) => {
                if card_id.trim().is_empty() {
                    return Err(CardPinError::Blank { field: "card_id" });
                }
                if agent_id.trim().is_empty() {
                    return Err(CardPinError::Blank { field: "agent_id" });
                }
                Ok(Some(Self { card_id, agent_id }))
            }
        }
    }

    /// The pinned card key.
    #[must_use]
    pub fn card_id(&self) -> &str {
        &self.card_id
    }

    /// The pinned author.
    #[must_use]
    pub fn agent_id(&self) -> &str {
        &self.agent_id
    }

    /// Refuses a card or author a call carries that is not this pin's, so an
    /// argument that slipped past the proxy cannot move the write.
    fn admit(
        &self,
        tool: &'static str,
        card_id: Option<&str>,
        agent_id: Option<&str>,
    ) -> Result<(), CardToolError> {
        if let Some(card_id) = card_id {
            check_card_key(tool, "card_id", card_id)?;
        }
        if let Some(card_id) = card_id
            && card_id != self.card_id
        {
            return Err(CardToolError::CardOutsidePin {
                tool,
                card_id: card_id.to_owned(),
                pinned: self.card_id.clone(),
            });
        }
        if let Some(agent_id) = agent_id
            && agent_id != self.agent_id
        {
            return Err(CardToolError::AgentOutsidePin {
                tool,
                agent_id: agent_id.to_owned(),
                pinned: self.agent_id.clone(),
            });
        }
        Ok(())
    }
}

/// Who is asking to write on a card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BoardCaller<'s> {
    /// The orchestrator's own connection: no card pin and no authority binding.
    Orchestrator,
    /// An agent whose serve is pinned to one card.
    Agent(&'s CardPin),
}

/// The key of the card `caller` may write on, given the card it named.
///
/// Every card tool, single or batched, passes the card it names through here,
/// so which cards a caller reaches is one rule for all of them. The board is
/// one level: the orchestrator reaches every card on it, and an agent reaches
/// the card it is pinned to and no other. A rule that compares the caller's
/// level with the card's belongs here; this function deliberately holds no
/// level of its own, because levels are not yet designed.
///
/// # Errors
/// [`CardToolError::CardOutsidePin`] when an agent names a card other than its
/// own; [`CardToolError::CardNotNamed`] when the orchestrator names none.
pub(crate) fn reach<'a>(
    tool: &'static str,
    caller: BoardCaller<'a>,
    named: Option<&'a str>,
) -> Result<&'a str, CardToolError> {
    if let Some(key) = named {
        check_card_key(
            tool,
            if matches!(
                tool,
                "hylla_card_get" | "hylla_card_ask" | "hylla_card_batch" | "hylla_question_ask"
            ) {
                "card_id"
            } else {
                "card_key"
            },
            key,
        )?;
    }
    let card = match (caller, named) {
        (BoardCaller::Agent(pin), named) => {
            pin.admit(tool, named, None)?;
            pin.card_id()
        }
        (BoardCaller::Orchestrator, Some(named)) => named,
        (BoardCaller::Orchestrator, None) => return Err(CardToolError::CardNotNamed { tool }),
    };
    #[cfg(test)]
    reach_stand_in::check(tool, card)?;
    Ok(card)
}

/// Whether `caller` reaches card `id`, by the key its row holds. No caller chose
/// that key, so a key shaped like a work id is damage on the row: the refusal
/// that teaches a caller to name a key would quote the row to the caller.
fn reaches_stored(
    tool: &'static str,
    caller: BoardCaller<'_>,
    id: &NodeId,
    key: &str,
) -> Result<bool, CardToolError> {
    match reach(tool, caller, Some(key)) {
        Ok(_) => Ok(true),
        Err(CardToolError::CardOutsidePin { .. }) => Ok(false),
        Err(CardToolError::CardKeyIsNodeId { .. }) => Err(CardToolError::work(
            tool,
            WorkError::Corrupt {
                id: id.clone(),
                reason: "the stored card key has the shape of a work id".to_owned(),
            },
        )),
        Err(other) => Err(other),
    }
}

/// Whether a test run asked `hylla_card_get` to print its board-size timings.
#[cfg(test)]
mod board_size_measure {
    /// True when `HYLLA_MEASURE_BOARD_SIZES` is set; only its presence counts.
    pub(super) fn enabled() -> bool {
        std::env::var_os("HYLLA_MEASURE_BOARD_SIZES").is_some()
    }
}

/// A rule a test places inside [`reach`] where a level rule would go, so a test
/// can prove that every card write asks it: a write that skips [`reach`] is not
/// refused by it.
#[cfg(test)]
pub(crate) mod reach_stand_in {
    use std::cell::RefCell;

    use super::CardToolError;

    /// What the stand-in's refusal names as the pin it compared against, so a
    /// test tells it from a real pin refusal.
    pub(crate) const RULE: &str = "stand-in reach rule";

    thread_local! {
        static REFUSED: RefCell<Option<String>> = const { RefCell::new(None) };
    }

    /// Makes [`super::reach`] refuse `card` on this thread; `None` lifts it.
    pub(crate) fn refuse(card: Option<&str>) {
        REFUSED.with(|r| *r.borrow_mut() = card.map(str::to_owned));
    }

    pub(super) fn check(tool: &'static str, card: &str) -> Result<(), CardToolError> {
        REFUSED.with(|r| match r.borrow().as_deref() {
            Some(refused) if refused == card => Err(CardToolError::CardOutsidePin {
                tool,
                card_id: card.to_owned(),
                pinned: RULE.to_owned(),
            }),
            _ => Ok(()),
        })
    }
}

/// Card-tool failures; each names what it refused.
#[derive(Debug, thiserror::Error)]
pub(crate) enum CardToolError {
    /// No work graph is wired; answering would invent an empty board.
    #[error("`{tool}` unavailable: no work.db configured on this server")]
    WorkNotConfigured { tool: &'static str },
    /// Mixed settings inputs cannot certify a pending page, and a queue read
    /// whose columns kept changing has no rows judged by a sight read after them.
    #[error("delivery settings or private columns changed during this read; ask again")]
    DeliverySettingsChanged,
    /// The serve carries no card pin, so no call can prove which card it owns.
    #[error("`{tool}` refused: this serve is not pinned to a card")]
    NotPinned { tool: &'static str },
    /// The call names a card other than the pinned one.
    #[error("`{tool}` refused on card `{card_id}`: this serve is pinned to card `{pinned}`")]
    CardOutsidePin {
        tool: &'static str,
        card_id: String,
        pinned: String,
    },
    /// The call names an author other than the pinned agent.
    #[error("`{tool}` refused for agent `{agent_id}`: this serve is pinned to agent `{pinned}`")]
    AgentOutsidePin {
        tool: &'static str,
        agent_id: String,
        pinned: String,
    },
    /// The orchestrator named no card, and it has no pinned one to fall back on.
    #[error(
        "`{tool}` refused: a card must be named; this serve is pinned to no card, so name it with `card_key`"
    )]
    CardNotNamed { tool: &'static str },
    /// The orchestrator named no writer, and it has no pinned one to fall back on.
    #[error(
        "`{tool}` refused: a writer must be named; this serve is pinned to no agent, so name it with `author`"
    )]
    AuthorNotNamed { tool: &'static str },
    /// A pin argument arrived on a serve that carries no pin to hold it to.
    #[error(
        "`{tool}` refused: `{arg}` is a card pin and this serve carries none; name the card with `card_key` and the writer with `author`"
    )]
    PinArgWithoutPin {
        tool: &'static str,
        arg: &'static str,
    },
    /// The named id is not a card in work.db.
    #[error("`{tool}` refused: card `{card_id}` does not exist in work.db")]
    CardNotFound { tool: &'static str, card_id: String },
    #[error("`{tool}` refused: `{field}`: this is a node id; pass the card key {card_key}")]
    CardKeyIsNodeId {
        tool: &'static str,
        field: &'static str,
        node_id: String,
        card_key: String,
    },
    /// No card has the named key and more than one key begins with it, so
    /// which card is meant is not decidable.
    #[error(
        "`{tool}` refused: no card is keyed `{prefix}` and {} card keys begin with it: {}; give more of the key",
        matches.len(),
        matches.join(", ")
    )]
    CardKeyAmbiguous {
        tool: &'static str,
        prefix: String,
        matches: Vec<String>,
    },
    /// A channel contributor can archive only its own cards, as itself.
    #[error(
        "`{tool}` refused: channel `{author}` may archive only its own cards as itself; card `{card_key}` is not authorized"
    )]
    ArchiveNotOwned {
        tool: &'static str,
        author: String,
        card_key: String,
    },
    /// An orchestrator-only tool was called on a card-pinned (agent) serve.
    #[error("`{tool}` is orchestrator-only; this serve is pinned to card `{pinned}`")]
    OrchOnly { tool: &'static str, pinned: String },
    /// A queue tool was called on a card-pinned serve. Any session may use the
    /// queue under its own name; a pinned serve answers for one card and has
    /// no such name to act as.
    #[error(
        "`{tool}` works by a session's own channel name; this serve is pinned to card `{pinned}`, so it has no queue"
    )]
    QueuePinned { tool: &'static str, pinned: String },
    /// A card-pinned agent asked to escalate; only the orchestrator does.
    #[error(
        "`{tool}` refused: only the orchestrator sends an escalation; this serve is pinned to card `{pinned}`"
    )]
    EscalateOrchOnly { tool: &'static str, pinned: String },
    /// A card-pinned agent named recipients; its writes go where its policy
    /// sends them, and only the orchestrator addresses other sessions.
    #[error(
        "`{tool}` refused: only the orchestrator names recipients with `to`; this serve is pinned to card `{pinned}`"
    )]
    RecipientsOrchOnly { tool: &'static str, pinned: String },
    /// An escalation named an archived card: the board does not show it, so
    /// it cannot go on top and a tap on its push would find nothing.
    #[error(
        "`{tool}` refused: card `{card_id}` is archived, so an escalation cannot put it on top; unarchive it first"
    )]
    EscalateArchived { tool: &'static str, card_id: String },
    /// An escalation named the developer as its writer: it is written to
    /// tell him, so it is never his own.
    #[error(
        "`{tool}` refused: an escalation tells the developer, so it cannot be written as `{author}`"
    )]
    EscalateAsDeveloper { tool: &'static str, author: String },
    /// The call named the person as its writer. The person writes only
    /// through the app, the phone or the command line; an agent writing as
    /// them would be taken for their own word and sent on as theirs.
    #[error(
        "`{tool}` refused: `{author}` is the person, who writes only in the app, on the phone or with the command line; name yourself as the writer"
    )]
    AsThePerson { tool: &'static str, author: String },
    /// The work graph rejected the read or write.
    #[error("`{tool}` failed: {}", ToAgent(.source))]
    Work {
        tool: &'static str,
        #[source]
        source: Box<WorkError>,
    },
    /// Board data failed a check, so this call cannot complete: a stored row
    /// that cannot be read, an id with no row where it was looked up, a record
    /// that cannot encode or breaks a write's contract, or a write refused by a
    /// fault no read cures. It holds no id
    /// and no row text, because the row may be on a card the caller has no
    /// access to. Every caller of a card tool gets this same reply. The log has
    /// the detail.
    #[error("`{tool}` cannot complete: {}", BOARD_DATA_FAILED)]
    ReadCannotComplete { tool: &'static str },
    /// The id names no comment, question, answer or outcome this caller may
    /// read. One answer for an id that names nothing and for an entry beyond
    /// the caller's reach, so a refusal never says what another card holds.
    #[error(
        "`{tool}` refused: `{entry_id}` is not a comment, question, answer or outcome on a card you can read"
    )]
    EntryNotFound {
        tool: &'static str,
        entry_id: String,
    },
    /// A page cursor naming a child the card no longer has, so where the
    /// next page starts is not decidable.
    #[error(
        "`{tool}` refused: cursor `{cursor}` is not one of this card's children now; start again without a cursor"
    )]
    ChildCursorStale { tool: &'static str, cursor: String },
    /// A read naming a card that is archived, without asking for archived cards.
    #[error("`{tool}` refused: card `{card_id}` is archived; set `include_archived` to read it")]
    NamedCardArchived { tool: &'static str, card_id: String },
    /// A page of no items could never move a cursor forward.
    #[error("`{tool}` refused: limit must be at least 1; omit it for every child")]
    ZeroLimit { tool: &'static str },
    /// The id is not a question in work.db.
    #[error("`{tool}` refused: question `{question_id}` does not exist in work.db")]
    QuestionNotFound {
        tool: &'static str,
        question_id: String,
    },
    /// No size limits are wired, so nothing bounds what would be written.
    #[error("`{tool}` unavailable: no work.limits declaration is wired on this server")]
    LimitsNotConfigured { tool: &'static str },
    /// No notify declaration is wired, so a question could not say whether it
    /// reached the developer.
    #[error("`{tool}` unavailable: no notify declaration is wired on this server")]
    NotifyNotConfigured { tool: &'static str },
    /// No settings.db is wired, so no column is declared.
    #[error("`{tool}` unavailable: no settings.db configured, so no column is declared")]
    SettingsNotConfigured { tool: &'static str },
    /// A `settings.db` read failed. `what` names that read, since one tool makes several and
    /// the person must know which declaration to fix.
    #[error("`{tool}` failed {what}: {source}")]
    Settings {
        tool: &'static str,
        what: &'static str,
        #[source]
        source: Box<hylla_settings::SettingsError>,
    },
    /// No attachment size limit is declared, so no file's size can be checked
    /// before it is read.
    #[error(
        "`{tool}` unavailable: settings.db declares no `{}`, so no file size can be checked; declare one with hylla_settings_attachment_limits_set, or \"Largest attachment\" in Settings",
        hylla_settings::ATTACHMENT_LIMITS_KEY
    )]
    AttachmentLimitsUndeclared { tool: &'static str },
    /// A file outside every project, with no project to copy it into: the
    /// server works in none, and the desktop has none open.
    #[error(
        "`{tool}` refused: a file outside the project is copied into the project's attachments folder, and there is no project; start the server inside a project, or open one in Hylla"
    )]
    AttachmentNoProject { tool: &'static str },
    /// A file outside the project could not be copied into it.
    #[error("`{tool}` could not copy a file into the project: {source}")]
    AttachmentCopy {
        tool: &'static str,
        #[source]
        source: Box<hylla_work::new_file::NewFileError>,
    },
    /// A link names nothing the caller can link: a person the board knows no name for, a
    /// comment that is not on a card, or a node that is not what its kind says.
    #[error("`{tool}` refused: link {key:?}: {reason}")]
    BadLink {
        tool: &'static str,
        key: String,
        reason: String,
    },
    /// An attachment target that is neither the card nor something on it.
    #[error(
        "`{tool}` refused: `{target_id}` is not card `{card_id}` or a comment, question, answer or outcome on it"
    )]
    TargetNotOnCard {
        tool: &'static str,
        target_id: String,
        card_id: String,
    },
    /// Input the caller can fix: the work graph refused it by name.
    #[error("`{tool}` refused: {}", ToAgent(.source))]
    Refused {
        tool: &'static str,
        code: &'static str,
        #[source]
        source: Box<WorkError>,
    },
    /// The card landed in a column that needs the developer, but the question
    /// that asks him about it did not.
    #[error(
        "`{tool}`: card `{card_id}` is now in `{column}`, but the question asking the developer about it was not written: {}; ask it with hylla_question_ask",
        ToAgent(.source)
    )]
    NeedsYouNotRaised {
        tool: &'static str,
        card_id: String,
        column: String,
        #[source]
        source: Box<WorkError>,
    },
    /// As [`Self::NeedsYouNotRaised`], stopped by board data that failed a
    /// check. It holds no id or row text, for the reason
    /// [`Self::ReadCannotComplete`] gives.
    #[error(
        "`{tool}`: card `{card_id}` is now in `{column}`, but the question asking the developer about it was not written: {}; ask it with hylla_question_ask",
        BOARD_DATA_FAILED
    )]
    NeedsYouRowUnreadable {
        tool: &'static str,
        card_id: String,
        column: String,
    },
    /// One batch item failed its checks, so no item was written.
    #[error("`{batch}` item {index} refused, so nothing was written: {source}")]
    BatchItem {
        batch: &'static str,
        index: usize,
        #[source]
        source: Box<CardToolError>,
    },
    /// A batch stopped partway; `items` says which landed.
    #[error("`{batch}` stopped: {reason}; {landed}")]
    BatchIncomplete {
        batch: &'static str,
        reason: String,
        landed: String,
        items: Vec<BatchItemOutcome>,
    },
    /// A batch item's audit row could not be written, so the item was not run.
    #[error("`{tool}` audit.db tool-call record failed: {detail}")]
    AuditWrite { tool: &'static str, detail: String },
    /// The serve was started without `--board-channel`, so it speaks for no
    /// recipient and has nothing to acknowledge.
    #[error(
        "`{tool}` refused: this serve was started without --board-channel, so it receives no board items to acknowledge"
    )]
    BoardChannelOff { tool: &'static str },
    /// A write as the queue's holder from a serve that is not one the holders
    /// write through, with words saying which serve may.
    #[error("`{tool}` refused: {reason}")]
    HolderNotBound { tool: &'static str, reason: String },
    /// The item named is not on the card named.
    #[error(
        "`{tool}` refused: `{item_id}` is not a card, comment, question or answer on card `{card_id}`"
    )]
    ItemNotOnCard {
        tool: &'static str,
        item_id: String,
        card_id: String,
    },
    /// The item is not addressed to this serve's channel author, so it is not
    /// theirs to acknowledge.
    #[error("`{tool}` refused: `{item_id}` is not addressed to `{recipient}`")]
    NotAddressed {
        tool: &'static str,
        item_id: String,
        recipient: String,
    },
    /// A column whose cards are the person's alone: no agent reads or writes
    /// them.
    #[error(
        "`{tool}` refused: the column `{column}` is the person's own; agents neither read nor put cards there"
    )]
    PrivateColumn { tool: &'static str, column: String },
    /// A column, colour, card kind or entry label the board does not declare,
    /// or one named badly; the refusal lists what the board declares.
    #[error("`{tool}` refused: {source}")]
    Declaration {
        tool: &'static str,
        code: &'static str,
        #[source]
        source: Box<hylla_settings::SettingsError>,
    },
    /// A column still holding cards was asked to go.
    #[error("`{tool}` refused: {source}")]
    ColumnNotEmpty {
        tool: &'static str,
        #[source]
        source: Box<BoardControlError>,
    },
    /// A change to the person's settings without their yes to it, or with a
    /// yes already used.
    #[error("`{tool}` refused: {source}")]
    NotApproved {
        tool: &'static str,
        #[source]
        source: Box<BoardControlError>,
    },
    /// A card's title or text changed by someone other than its maker, or a
    /// card leaving the person's own column that names no one.
    #[error("`{tool}` refused: {source}")]
    NotAllowed {
        tool: &'static str,
        #[source]
        source: Box<BoardControlError>,
    },
    /// A batch `edit` of a card an earlier item in the same batch writes or reads. The edit is
    /// anchored on the version its caller read, which that earlier item's write would make
    /// stale by the time the edit lands, so the batch would stop partway; it is refused before
    /// anything is written instead.
    #[error(
        "`{tool}` refused: an earlier item in this batch names card {card_id}, so this edit's version would be stale when it lands; put the edit before every other item on that card, or send it in its own call"
    )]
    EditAfterBatchItem { tool: &'static str, card_id: String },
    /// A patch op that names no one unit of the card's text as read, or the text could not be
    /// read as units at all.
    #[error("`{tool}` refused: {source}")]
    Unit {
        tool: &'static str,
        #[source]
        source: Box<units::UnitError>,
    },
    /// Stored facts could not support a read of the queue, so it answers nothing
    /// rather than a partial list that reads as complete.
    #[error("`{tool}` failed: {source}")]
    QueueRead {
        tool: &'static str,
        #[source]
        source: Box<hylla_work::QueueHolesError>,
    },
    /// An archive purge the caller declared badly, or one not yet reviewed:
    /// nothing was deleted, and the words say what to fix.
    #[error("`{tool}` refused: {reason}")]
    PurgeRefused { tool: &'static str, reason: String },
}

/// The sessions a write by `author` is addressed to. Each must be a name
/// `hylla serve --board-channel` takes, so none names a channel that can
/// never exist, and none may repeat. The writer's own name is refused too,
/// since no channel hands a session what it wrote, so it would reach no one.
fn recipients(
    tool: &'static str,
    author: &Author,
    to: Vec<String>,
) -> Result<Vec<String>, CardToolError> {
    let refuse = |name: &String, reason| {
        CardToolError::refused_or_work(
            tool,
            WorkError::BadRecipient {
                name: name.clone(),
                reason,
            },
        )
    };
    hylla_work::check_recipients(&to)
        .map_err(|source| CardToolError::refused_or_work(tool, source))?;
    for name in &to {
        channel_name(tool, name)?;
        if name == author.as_str() {
            return Err(refuse(
                name,
                "it is the writer, and no session is handed what it wrote",
            ));
        }
    }
    Ok(to)
}

/// Refuses a name `hylla serve --board-channel` could never take, so no write
/// waits on a session that can never exist.
fn channel_name(tool: &'static str, name: &str) -> Result<(), CardToolError> {
    if let Some(reason) = hylla_config::board_name_refusal(name) {
        return Err(CardToolError::refused_or_work(
            tool,
            WorkError::BadRecipient {
                name: name.to_owned(),
                reason,
            },
        ));
    }
    Ok(())
}

/// Addressable writers on `card`: its effective maker and each entry's
/// writer, excluding system. A card an
/// earlier item of the same batch makes is not written yet, so no one has
/// written on it.
///
/// Every addressed write asks this, so it reads this card's rows alone: a
/// whole-board read would make each send slower as the board grows. A bad
/// receipt, file or link on the thread says nothing of who wrote, so the
/// thread read skips them and cannot fail on them.
async fn card_writers(work: &WorkGraph, card: &NodeId) -> Result<Vec<String>, WorkError> {
    let at = work.high_water().await?;
    let Some(fact) = work
        .card_facts_of_at(std::slice::from_ref(card), at)
        .await?
        .into_iter()
        .next()
    else {
        return Ok(Vec::new());
    };
    // HEAD's author is whoever last moved or archived the card.
    let maker = work
        .card_at(card, fact.first_start)
        .await?
        .ok_or_else(|| WorkError::Corrupt {
            id: card.clone(),
            reason: "a card at HEAD with no first version".to_owned(),
        })?
        .node
        .author;
    let Some(head) = work.card_writers_head_at(card, at).await? else {
        return Ok(Vec::new());
    };
    let maker = head.node_ref(card)?.effective_maker(&maker);
    let mut names = vec![maker.as_str().to_owned()];
    for entry in head.sources_into(card, WorkEdgeKind::On) {
        names.push(head.node(&entry)?.author.as_str().to_owned());
        for answer in head.sources_into(&entry, WorkEdgeKind::Answers) {
            names.push(head.node(&answer)?.author.as_str().to_owned());
        }
    }
    names.retain(|name| name != hylla_config::BOARD_SYSTEM);
    Ok(names)
}

impl HyllaServer {
    /// MCP writes as an agent, never as the person, even after a rename.
    /// Only the aliases row is needed, not every identity on the board.
    async fn writer(
        &self,
        tool: &'static str,
        name: impl Into<String>,
    ) -> Result<Author, CardToolError> {
        let name = name.into();
        if name.trim().eq_ignore_ascii_case(hylla_work::DEVELOPER) {
            return Err(CardToolError::AsThePerson { tool, author: name });
        }
        let author =
            Author::named(name).map_err(|source| CardToolError::refused_or_work(tool, source))?;
        if let Some(settings) = &self.settings {
            let aliases = settings
                .board_aliases()
                .await
                .map_err(|source| CardToolError::settings(tool, READING_NAMES, source))?;
            let names = hylla_settings::BoardNames::new(aliases, Vec::new());
            if names.current(author.as_str()) == names.current(hylla_work::DEVELOPER) {
                return Err(CardToolError::AsThePerson {
                    tool,
                    author: author.as_str().to_owned(),
                });
            }
        }
        Ok(author)
    }

    /// Who a write by `author` reaches: each of `to`, every one as the
    /// current name it means, as [`hylla_work::address_message`] rules it
    /// under `terms`, read through this serve's board-name locks. Nothing is
    /// read out of the text: a typed `@name` is plain text. Every name must
    /// be known on the board (a bound session, the developer, a declared
    /// default, or a writer on `card`) and not proven ended (its lock file
    /// there and free). Anything else is refused before anything is written. A serve with no settings names no
    /// recipient.
    async fn addressed(
        &self,
        tool: &'static str,
        author: &Author,
        to: Vec<String>,
        card: Option<&NodeId>,
        terms: SendTerms<'_>,
    ) -> Result<Reached, CardToolError> {
        let to = recipients(tool, author, to)?;
        if to.is_empty() {
            return Ok(Reached { to, not_held: None });
        }
        let settings = self
            .settings
            .as_ref()
            .ok_or(CardToolError::SettingsNotConfigured { tool })?;
        let names = settings
            .board_names()
            .await
            .map_err(|source| CardToolError::settings(tool, READING_NAMES, source))?;
        let others = self.known_besides_sessions(tool, card).await?;
        let sent = hylla_work::address_message(
            &names,
            &others,
            author.as_str(),
            &to,
            terms,
            hylla_work::send_locks(self.board_sessions_dir.as_deref()),
        )
        .map_err(|e| {
            let (code, name, reason) = match e {
                hylla_work::AddressError::Unknown { names } => (
                    "recipient-invalid",
                    names.join(", "),
                    "no session or person on this board has that name: a session gets one when its serve binds --board-channel",
                ),
                hylla_work::AddressError::Repeated { name } => (
                    "recipient-invalid",
                    name,
                    "it names a session already named under another name",
                ),
                hylla_work::AddressError::ToSelf { name } => (
                    "recipient-invalid",
                    name,
                    "it is another name of the writer, and no session is handed what it wrote",
                ),
                hylla_work::AddressError::NotAlive { names } => (
                    "recipient-not-alive",
                    names.join(", "),
                    hylla_work::NOT_ALIVE_REASON,
                ),
            };
            CardToolError::Refused {
                tool,
                code,
                source: Box::new(WorkError::BadRecipient { name, reason }),
            }
        })?;
        Ok(Reached {
            not_held: told_logged(tool, &sent),
            to: sent.to,
        })
    }

    /// Whom a reply to `asker` goes to: the asker alone, refused for nothing,
    /// as [`hylla_work::reply_to_asker`] rules it. A serve with no settings
    /// reads no names, and tells nothing; a failed read of the names is told
    /// as [`hylla_work::NOT_READ_NOTE`].
    async fn reply_to(&self, tool: &'static str, asker: &str) -> Reached {
        let to = vec![asker.to_owned()];
        let Some(settings) = self.settings.as_ref() else {
            return Reached { to, not_held: None };
        };
        let names = match settings.board_names().await {
            Ok(names) => names,
            Err(error) => {
                tracing::warn!(%error, tool, "who runs under the asker's name could not be read");
                return Reached {
                    to,
                    not_held: Some(NotHeldOutput {
                        names: Vec::new(),
                        note: hylla_work::NOT_READ_NOTE.to_owned(),
                    }),
                };
            }
        };
        let sent = hylla_work::reply_to_asker(
            &names,
            asker,
            hylla_work::send_locks(self.board_sessions_dir.as_deref()),
        );
        Reached {
            not_held: told_logged(tool, &sent),
            to: sent.to,
        }
    }

    /// Who a write may name beside the bound sessions: the developer, each
    /// declared default, and each writer on `card`. A send still refuses each
    /// agent among them that ran and is not running now.
    async fn known_besides_sessions(
        &self,
        tool: &'static str,
        card: Option<&NodeId>,
    ) -> Result<Vec<String>, CardToolError> {
        let settings = self
            .settings
            .as_ref()
            .ok_or(CardToolError::SettingsNotConfigured { tool })?;
        let mut others = vec![hylla_work::DEVELOPER.to_owned()];
        others.extend(
            settings
                .board_recipients()
                .await
                .map_err(|source| CardToolError::settings(tool, READING_RECIPIENTS, source))?
                .map(|r| r.default)
                .unwrap_or_default(),
        );
        if let Some(card) = card {
            let work = self.work_for(tool)?;
            others.extend(
                card_writers(work, card)
                    .await
                    .map_err(|source| CardToolError::work(tool, source))?,
            );
        }
        Ok(others)
    }
}

/// The answer to `next`, by a view read after it and naming each returned row's
/// blockers: a rival may have rewritten a row since to stop naming one, and a view
/// without it would count a blocker the reader sees as out of its sight.
async fn next_answer(
    work: &WorkGraph,
    declared: &QueueDeclared,
    tool: &'static str,
    who: &str,
    next: hylla_work::NextWork,
) -> Result<BoardNextOutput, CardToolError> {
    use hylla_work::NextWork;
    let named: Vec<NodeId> = match &next {
        NextWork::Current(row) | NextWork::Next(row) => row.record.blocked_by.clone(),
        NextWork::Waiting(rows) => rows
            .iter()
            .flat_map(|(row, _)| row.record.blocked_by.iter().cloned())
            .collect(),
    };
    let head = work
        .queue_view(&named)
        .await
        .map_err(|source| CardToolError::work(tool, source))?;
    declared.answer(&head, tool, |reader| BoardNextOutput::of(who, next, reader))
}

/// Whether an item addressed to `to` is the developer's to hear about on his
/// phone: one naming no one is his, as every agent write was before `to`.
fn tells_developer(to: &[String]) -> bool {
    to.is_empty() || to.iter().any(|name| name == hylla_work::DEVELOPER)
}

/// What a write addressed only to other sessions reports for the push it did
/// not make.
const ELSEWHERE: NotifyOutcome = NotifyOutcome {
    status: NotifyStatus::Elsewhere,
    error: None,
};

// What each `settings.db` read is, in the words its failure names.
const READING_NAMES: &str = "reading the board's session names and aliases";
const READING_RECIPIENTS: &str = "reading the board's default recipients";
const READING_COLUMNS: &str = "reading the board's columns";
const READING_QUEUE: &str = "reading the board's queue";
const READING_SETTLED: &str = "reading the board's settled columns";
const READING_CARD_KINDS: &str = "reading the board's card kinds";
const READING_ENTRY_LABELS: &str = "reading the board's entry labels";
const READING_COLOURS: &str = "reading the board's colours";
const READING_ARCHIVED_LANE: &str = "reading whether the board shows its archived cards";
const READING_ATTACHMENT_LIMITS: &str = "reading the attachment size limit";
const READING_OPEN_PROJECT: &str = "reading the project the desktop has open";
const FINDING_MENTION: &str = "finding the id a mention names";
const USING_DECLARATIONS: &str = "using the board's declarations";
const READING_WHO_RUNS: &str = "reading the board's names, agent records, agent types and queue";

/// What a reply, a log line and a warning say of a failure whose detail stays in
/// the log. True of every such failure: not all of them come from reading a row.
///
/// Public so that `hylla serve`'s workflow refusal prints this one sentence for a
/// storage fault too.
pub const BOARD_DATA_FAILED: &str = "board data failed a check; the server log has the detail";

/// All an agent is told of any drift. Its next step is a fresh read whatever the
/// other writer did, so naming the change buys it nothing and tells it what the
/// person did on a card going private. Public cards read the same, since words
/// kept for private races would themselves tell.
///
/// Named limit: an agent told this learns that someone wrote to a card it was just
/// reading. It does not learn who or what.
///
/// Public so that `hylla serve`'s workflow refusal prints this one sentence: the
/// two agent edges must not differ.
pub const DRIFT_TO_AN_AGENT: &str = "another writer changed it first";

/// A work-graph failure in the words an agent reads. The person's screens read
/// [`WorkError`] itself, so the error keeps what changed for them. A raw storage
/// refusal that lost a race reads as a drift here, one that is a fault reads as
/// [`BOARD_DATA_FAILED`], and [`log_raw_cas_refusal`] keeps either for the person.
pub(crate) struct ToAgent<'a>(pub(crate) &'a WorkError);

impl std::fmt::Display for ToAgent<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            WorkError::Drift { .. } => f.write_str(DRIFT_TO_AN_AGENT),
            raw if raw.is_raw_cas_race() => f.write_str(DRIFT_TO_AN_AGENT),
            fault if fault.is_raw_cas_fault() => f.write_str(BOARD_DATA_FAILED),
            other => std::fmt::Display::fmt(other, f),
        }
    }
}

/// What the log says beside a storage refusal the agent's reply does not name.
const RAW_CAS_REFUSAL_LOGGED: &str = "a write was refused; the agent read only fixed words";

/// Keeps a raw storage refusal where a person can find it. An agent's reply says
/// fixed words for it, so a write out of retries or a fault in stored history
/// would otherwise go unseen. The server log is that place.
pub(crate) fn log_raw_cas_refusal(tool: &str, source: &WorkError) {
    if source.is_raw_cas_refusal() {
        tracing::error!(tool, error = %source, "{RAW_CAS_REFUSAL_LOGGED}");
    }
}

impl CardToolError {
    /// How a work-graph failure enters this type on a tool's normal path, so
    /// every reply and every batch item's text gets the same answer. This seals
    /// a row failure, and [`Self::refused_or_work`] and [`Self::board`] reach it.
    /// Two other points seal one the same way: the closure in `raise_needs_you`,
    /// whose reply still names the card, and `run_board_pending`, whose warning
    /// sits in a successful reply.
    ///
    /// Known routes that are not sealed, on card
    /// 327d6bc3-03db-4103-a8d9-ca1531ecc917: the `{e}` in `push_question`'s
    /// reply, the `Err(e)` arm of `push_if_wanted`, whose text reaches the same
    /// reply, [`Self::settings`], and a row failure on `hylla_board_search`, which
    /// has its own error type.
    ///
    /// The person's screens call the work graph directly and keep the id.
    fn work(tool: &'static str, source: WorkError) -> Self {
        if source.is_row_failure() {
            tracing::error!(tool, error = %source, "{BOARD_DATA_FAILED}");
            return Self::ReadCannotComplete { tool };
        }
        log_raw_cas_refusal(tool, &source);
        Self::Work {
            tool,
            source: Box::new(source),
        }
    }

    /// Splits a work-graph error into a caller refusal or a server failure.
    fn refused_or_work(tool: &'static str, source: WorkError) -> Self {
        let code = match &source {
            WorkError::UndeclaredColumn { .. } => "column-undeclared",
            // Still declared, so not "undeclared": a removal marked it, and
            // running that removal again is the fix the message names.
            WorkError::ColumnGoing { .. } => "column-being-removed",
            WorkError::InvalidRef { .. } | WorkError::DuplicateRef { .. } => "ref-invalid",
            WorkError::UnknownRef { .. } => "ref-not-found",
            WorkError::UnknownParent { .. } => "parent-not-found",
            WorkError::SelfParent { .. } => "parent-self",
            WorkError::ParentLoop => "parent-loop",
            WorkError::EmptyTitle | WorkError::BadTitle { .. } => "title-invalid",
            WorkError::EmptyBody { .. } => "body-empty",
            WorkError::TooLong { .. } => "too-long",
            WorkError::AlreadyAnswered { .. } => "already-answered",
            WorkError::AlreadyExists { .. } => "already-exists",
            WorkError::NotABoardCard { .. } => "not-a-board-card",
            WorkError::WrongKind { .. } => "wrong-kind",
            WorkError::Drift { .. } | WorkError::AssignmentDrift { .. } => "drift",
            WorkError::BadAssignment { .. } => "assignment-invalid",
            WorkError::UnknownVersion { .. } => "version-unknown",
            WorkError::RepeatedThreadEntry => "thread-entry-repeated",
            WorkError::ThreadNotAsRead => "thread-not-as-read",
            WorkError::StillReferenced { .. } => "still-referenced",
            WorkError::SystemAuthor => "author-is-system",
            WorkError::EmptyAuthor
            | WorkError::AuthorCharset { .. }
            | WorkError::InvalidKey { .. }
            | WorkError::PaddedName { .. } => "name-invalid",
            WorkError::AttachmentPath { .. } | WorkError::AttachmentMediaType { .. } => {
                "attachment-invalid"
            }
            WorkError::AttachmentTooLarge { .. } => "attachment-too-large",
            WorkError::IllegalEdge { .. } => "attachment-target-invalid",
            WorkError::BadTag { .. } | WorkError::EntryMetaNotTaken { .. } => "tag-invalid",
            WorkError::BadRecipient { .. } => "recipient-invalid",
            WorkError::Link(hylla_work::LinkError::KeyTaken { .. }) => "link-key-taken",
            WorkError::Link(hylla_work::LinkError::KeyUnknown { .. }) => "link-key-unknown",
            WorkError::Link(_) => "link-invalid",
            _ => return Self::work(tool, source),
        };
        Self::Refused {
            tool,
            code,
            source: Box::new(source),
        }
    }

    /// Splits a settings refusal into a caller's mistake or a server failure; a failure names
    /// `what` it was doing.
    fn settings(
        tool: &'static str,
        what: &'static str,
        source: hylla_settings::SettingsError,
    ) -> Self {
        use hylla_settings::SettingsError as S;
        let code = match &source {
            S::UnknownBoardDeclaration { what: "column", .. } => "column-undeclared",
            S::UnknownBoardDeclaration { .. } => "declaration-undeclared",
            S::InvalidBoardDeclaration { .. } => "declaration-invalid",
            S::BoardDeclarationInUse { .. } => "declaration-in-use",
            S::InvalidBoardQueue { .. } => "declaration-invalid",
            _ => {
                return Self::Settings {
                    tool,
                    what,
                    source: Box::new(source),
                };
            }
        };
        Self::Declaration {
            tool,
            code,
            source: Box::new(source),
        }
    }

    /// A failure of the core's read of who runs, as the card tools report a settings or a
    /// work-graph failure.
    pub(crate) fn agents_running(
        tool: &'static str,
        source: hylla_work::AgentsRunningError,
    ) -> Self {
        match source {
            hylla_work::AgentsRunningError::Settings(e) => {
                Self::settings(tool, READING_WHO_RUNS, e)
            }
            hylla_work::AgentsRunningError::Work(e) => Self::work(tool, e),
        }
    }

    /// A board-control refusal or failure, as the card tools report one.
    pub(crate) fn board(tool: &'static str, source: BoardControlError) -> Self {
        match source {
            BoardControlError::Work(e) => Self::refused_or_work(tool, *e),
            BoardControlError::Settings(e) => Self::settings(tool, USING_DECLARATIONS, *e),
            not_empty @ BoardControlError::ColumnNotEmpty { .. } => Self::ColumnNotEmpty {
                tool,
                source: Box::new(not_empty),
            },
            not_approved @ (BoardControlError::NotApproved { .. }
            | BoardControlError::ApprovalUsed { .. }) => Self::NotApproved {
                tool,
                source: Box::new(not_approved),
            },
            not_allowed @ (BoardControlError::NoRecipients { .. }
            | BoardControlError::NotTheAuthor { .. }
            | BoardControlError::EditorsRefused { .. }
            | BoardControlError::LinkDropOpen { .. }) => Self::NotAllowed {
                tool,
                source: Box::new(not_allowed),
            },
        }
    }
}

/// How many times a queue read is made before it refuses, each one after the
/// first because the person's columns changed during the one before.
pub(crate) const SIGHT_TRIES: usize = 3;

/// The refusal of a read whose every one of its [`SIGHT_TRIES`] had the person's
/// columns change under it, logged with the tool and the try count only: no card
/// key or text.
pub(crate) fn sight_kept_changing(tool: &'static str) -> CardToolError {
    tracing::warn!(
        tool,
        tries = SIGHT_TRIES,
        "a read refused: the person's columns changed on every try"
    );
    CardToolError::DeliverySettingsChanged
}

/// What one queue call goes by, read once so a read or write and its answer
/// agree on who may see what.
struct QueueDeclared {
    queue: hylla_settings::BoardQueue,
    sight: Sight,
    names: hylla_settings::BoardNames,
    columns: hylla_work::BoardColumns,
    settled: hylla_settings::BoardSettled,
}

impl QueueDeclared {
    fn rules(&self) -> hylla_work::QueueRules<'_> {
        hylla_work::QueueRules {
            queue: &self.queue,
            sight: &self.sight,
            names: &self.names,
            columns: &self.columns,
            settled: &self.settled,
        }
    }

    /// Why a write that leaves row `row` in `state` moves no card its release frees, as
    /// [`hylla_work::QueueRules::finish_fault`] says over `before`, read before the write.
    fn finish_warning(&self, before: &WorkHead, row: &NodeId, state: &str) -> Option<String> {
        self.rules().finish_fault(before, row, state)
    }

    /// An answer built for this caller's sight of the board in `head`. A tool
    /// that writes reads `head` before its write, so no read failure can report
    /// a write that landed as one that did not. `hylla_board_available` alone reads
    /// it after, since asking again answers the same and hands nothing over twice.
    fn answer<T>(
        &self,
        head: &WorkHead,
        tool: &'static str,
        build: impl FnOnce(&BlockerSight<'_>) -> Result<T, WorkError>,
    ) -> Result<T, CardToolError> {
        build(&BlockerSight {
            sight: &self.sight,
            head,
        })
        .map_err(|source| CardToolError::work(tool, source))
    }
}

/// Refusal code for an agent reaching a board-state write.
pub(crate) const BOARD_WRITE_FORBIDDEN: &str = "board-write-forbidden";

/// Refusal code for a write as the queue's holder from a serve not holding it.
pub(crate) const HOLDER_NOT_BOUND: &str = "holder-not-bound";

/// Board-state writes: no agent reaches one, its own card included.
const BOARD_STATE_WRITES: [&str; 14] = [
    "hylla_card_move",
    "hylla_card_archive",
    "hylla_card_unarchive",
    "hylla_card_delete",
    "hylla_board_purge_archived",
    "hylla_board_name_remove",
    "hylla_card_pin",
    "hylla_card_edit",
    "hylla_card_patch",
    "hylla_card_style",
    "hylla_assignment_set",
    "hylla_card_reparent",
    "hylla_board_column_change",
    BOARD_BATCH,
];

/// The queue as a session uses it, by the name its channel speaks for. A serve
/// pinned to one card has no queue, so these are not offered to it.
const QUEUE_TOOLS: [&str; 3] = [
    "hylla_board_next",
    "hylla_board_available",
    "hylla_assignment_report",
];

pub(crate) fn is_queue_tool(tool: &str) -> bool {
    QUEUE_TOOLS.contains(&tool)
}

/// The orchestrator's batch of board writes.
const BOARD_BATCH: &str = "hylla_board_batch";
/// A pinned agent's batch of writes onto its own card.
const CARD_BATCH: &str = "hylla_card_batch";

pub(crate) fn is_board_state_write(tool: &str) -> bool {
    BOARD_STATE_WRITES.contains(&tool)
}

impl CardToolError {
    fn code(&self) -> &'static str {
        match self {
            Self::WorkNotConfigured { .. } => "work-not-configured",
            Self::DeliverySettingsChanged => "delivery-settings-changed",
            Self::NotPinned { .. } => "card-not-pinned",
            Self::CardOutsidePin { .. } => "card-outside-pin",
            Self::AgentOutsidePin { .. } => "agent-outside-pin",
            Self::CardNotNamed { .. } => "card-not-named",
            Self::AuthorNotNamed { .. } => "author-not-named",
            Self::PinArgWithoutPin { .. } => "pin-arg-without-pin",
            Self::CardNotFound { .. } => "card-not-found",
            Self::CardKeyIsNodeId { .. } => "card-key-is-node-id",
            Self::CardKeyAmbiguous { .. } => "card-key-ambiguous",
            Self::ArchiveNotOwned { .. } => "archive-not-owned",
            Self::OrchOnly { tool, .. } if is_board_state_write(tool) => BOARD_WRITE_FORBIDDEN,
            Self::OrchOnly { .. } => "settings-admin-forbidden",
            Self::QueuePinned { .. } => "queue-pinned",
            Self::EscalateOrchOnly { .. } => "escalate-forbidden",
            Self::RecipientsOrchOnly { .. } => "recipients-forbidden",
            Self::EscalateArchived { .. } => "escalate-archived",
            Self::EscalateAsDeveloper { .. } => "escalate-as-developer",
            Self::AsThePerson { .. } => "author-is-the-person",
            Self::Work { .. } => "work-graph-failed",
            Self::ReadCannotComplete { .. } => "read-cannot-complete",
            Self::QuestionNotFound { .. } => "question-not-found",
            Self::EntryNotFound { .. } => "entry-not-found",
            Self::ChildCursorStale { .. } => "cursor-stale",
            Self::NamedCardArchived { .. } => "card-archived",
            Self::ZeroLimit { .. } => "limit-invalid",
            Self::SettingsNotConfigured { .. } => "settings-not-configured",
            Self::Settings { .. } => "settings-failed",
            Self::LimitsNotConfigured { .. } => "limits-not-configured",
            Self::NotifyNotConfigured { .. } => "notify-not-configured",
            Self::TargetNotOnCard { .. } => "attachment-target-invalid",
            Self::AttachmentLimitsUndeclared { .. } => "attachment-limits-undeclared",
            Self::AttachmentNoProject { .. } => "attachment-no-project",
            Self::AttachmentCopy { .. } => "attachment-copy-refused",
            Self::BadLink { .. } => "link-invalid",
            Self::Refused { code, .. } => code,
            Self::NeedsYouNotRaised { .. } | Self::NeedsYouRowUnreadable { .. } => {
                "needs-you-not-raised"
            }
            Self::BatchItem { source, .. } => source.code(),
            Self::BatchIncomplete { .. } => "batch-incomplete",
            Self::AuditWrite { .. } => "audit-write-failed",
            Self::BoardChannelOff { .. } => "board-channel-off",
            Self::HolderNotBound { .. } => HOLDER_NOT_BOUND,
            Self::ItemNotOnCard { .. } => "item-not-on-card",
            Self::NotAddressed { .. } => "not-addressed",
            Self::PrivateColumn { .. } => "column-private",
            Self::Declaration { code, .. } => code,
            Self::ColumnNotEmpty { .. } => "column-not-empty",
            Self::NotApproved { source, .. } => match **source {
                BoardControlError::ApprovalUsed { .. } => "approval-used",
                _ => "not-approved",
            },
            Self::NotAllowed { source, .. } => match **source {
                BoardControlError::NoRecipients { .. } => "no-recipients",
                BoardControlError::EditorsRefused { .. } => "editors-refused",
                BoardControlError::LinkDropOpen { .. } => "link-drop-open",
                _ => "not-the-author",
            },
            Self::Unit { source, .. } => source.code(),
            Self::EditAfterBatchItem { .. } => "edit-after-batch-item",
            Self::QueueRead { source, .. } => match **source {
                hylla_work::QueueHolesError::QueueAbsent => "queue-absent",
                hylla_work::QueueHolesError::LastPlacementUnknown => "queue-placement-unknown",
                hylla_work::QueueHolesError::LastPlacementMismatch => "queue-placement-mismatch",
                hylla_work::QueueHolesError::EvidenceSnapshotMismatch => "queue-evidence-mismatch",
                hylla_work::QueueHolesError::FutureEvidence => "queue-evidence-future",
                hylla_work::QueueHolesError::MalformedRow => "queue-row-malformed",
                hylla_work::QueueHolesError::CursorInvalid => "cursor-invalid",
                hylla_work::QueueHolesError::Work(_) => "work-graph-failed",
            },
            Self::PurgeRefused { .. } => "purge-refused",
        }
    }

    /// A read of the queue refused or failed, as the card tools report it.
    fn queue_read(tool: &'static str, source: hylla_work::QueueHolesError) -> Self {
        match source {
            hylla_work::QueueHolesError::Work(source) => Self::refused_or_work(tool, source),
            other => Self::QueueRead {
                tool,
                source: Box::new(other),
            },
        }
    }

    /// A server-side failure rather than input the caller can fix.
    fn is_internal(&self) -> bool {
        match self {
            Self::QueueRead { source, .. }
                if matches!(**source, hylla_work::QueueHolesError::CursorInvalid) =>
            {
                false
            }
            Self::Work { .. }
            | Self::QueueRead { .. }
            | Self::ReadCannotComplete { .. }
            | Self::WorkNotConfigured { .. }
            | Self::SettingsNotConfigured { .. }
            | Self::LimitsNotConfigured { .. }
            | Self::NotifyNotConfigured { .. }
            | Self::AttachmentLimitsUndeclared { .. }
            | Self::Settings { .. }
            | Self::NeedsYouNotRaised { .. }
            | Self::NeedsYouRowUnreadable { .. }
            | Self::BatchIncomplete { .. }
            | Self::AuditWrite { .. } => true,
            Self::BatchItem { source, .. } => source.is_internal(),
            Self::Unit { source, .. } => source.is_internal(),
            _ => false,
        }
    }

    /// The error's machine-readable half: its code, the refused value, and for
    /// a batch the item it names or every item's outcome.
    fn data(&self) -> serde_json::Value {
        match self {
            Self::BatchItem { index, source, .. } => {
                let mut data = source.data();
                data["batch_index"] = serde_json::json!(index);
                data
            }
            Self::BatchIncomplete { items, .. } => {
                serde_json::json!({ "hylla_error": self.code(), "items": items })
            }
            _ => {
                let mut data = serde_json::json!({ "hylla_error": self.code() });
                if matches!(self, Self::DeliverySettingsChanged) {
                    data["retryable"] = serde_json::json!(true);
                }
                if let Some((field, value)) = self.refused_value() {
                    data[field] = serde_json::Value::String(value);
                }
                if let Self::CardKeyIsNodeId {
                    field,
                    node_id,
                    card_key,
                    ..
                } = self
                {
                    data["field"] = serde_json::json!(field);
                    data["node_id"] = serde_json::json!(node_id);
                    data["card_key"] = serde_json::json!(card_key);
                }
                if let Self::CardKeyAmbiguous { matches, .. } = self {
                    data["matches"] = serde_json::json!(matches);
                }
                data
            }
        }
    }

    /// The refused value, keyed by its field, so a caller need not parse prose.
    fn refused_value(&self) -> Option<(&'static str, String)> {
        match self {
            Self::CardNotFound { card_id, .. }
            | Self::NamedCardArchived { card_id, .. }
            | Self::NeedsYouNotRaised { card_id, .. }
            | Self::NeedsYouRowUnreadable { card_id, .. }
            | Self::EditAfterBatchItem { card_id, .. }
            | Self::CardKeyAmbiguous {
                prefix: card_id, ..
            } => Some(("card_id", card_id.clone())),
            Self::QuestionNotFound { question_id, .. } => {
                Some(("question_id", question_id.clone()))
            }
            Self::EntryNotFound { entry_id, .. } => Some(("entry_id", entry_id.clone())),
            Self::ChildCursorStale { cursor, .. } => Some(("cursor", cursor.clone())),
            Self::TargetNotOnCard { target_id, .. } => Some(("target_id", target_id.clone())),
            Self::BadLink { key, .. } => Some(("link_key", key.clone())),
            Self::ItemNotOnCard { item_id, .. } | Self::NotAddressed { item_id, .. } => {
                Some(("item_id", item_id.clone()))
            }
            Self::PrivateColumn { column, .. } => Some(("column", column.clone())),
            Self::Unit { source, .. } => source.hash().map(|hash| ("region_hash", hash.to_owned())),
            Self::Declaration { source, .. } => match source.as_ref() {
                hylla_settings::SettingsError::UnknownBoardDeclaration { what, name, .. }
                | hylla_settings::SettingsError::InvalidBoardDeclaration { what, name, .. }
                | hylla_settings::SettingsError::BoardDeclarationInUse { what, name, .. } => {
                    Some((declaration_field(what), name.clone()))
                }
                _ => None,
            },
            Self::ColumnNotEmpty { source, .. } => match source.as_ref() {
                BoardControlError::ColumnNotEmpty { column, .. } => {
                    Some(("column", column.clone()))
                }
                _ => None,
            },
            Self::NotApproved { source, .. } => match source.as_ref() {
                BoardControlError::NotApproved { approved_by, .. }
                | BoardControlError::ApprovalUsed {
                    answer: approved_by,
                    ..
                } => Some(("approved_by", approved_by.to_string())),
                _ => None,
            },
            Self::Refused { source, .. } => match source.as_ref() {
                WorkError::UndeclaredColumn { column, .. } | WorkError::ColumnGoing { column } => {
                    Some(("column", column.clone()))
                }
                WorkError::UnknownRef { id } => Some(("work_ref", id.to_string())),
                WorkError::UnknownParent { id } => Some(("parent", id.to_string())),
                WorkError::StillReferenced { node, .. } => Some(("node", node.to_string())),
                WorkError::TooLong { field, .. } | WorkError::EmptyBody { field } => {
                    Some(("field", (*field).to_owned()))
                }
                WorkError::AttachmentPath { path, .. }
                | WorkError::AttachmentTooLarge { path, .. } => Some(("path", path.clone())),
                _ => None,
            },
            _ => None,
        }
    }
}

/// The wire field a refused board declaration's name rides under.
fn declaration_field(what: &str) -> &'static str {
    match what {
        "column" => "column",
        "colour" => "colour",
        "card kind" => "kind",
        "entry label" => "label",
        _ => "name",
    }
}

impl From<CardToolError> for rmcp::ErrorData {
    fn from(err: CardToolError) -> Self {
        let data = Some(err.data());
        if err.is_internal() {
            rmcp::ErrorData::internal_error(err.to_string(), data)
        } else {
            rmcp::ErrorData::invalid_params(err.to_string(), data)
        }
    }
}

/// `hylla_card_get` input.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CardGetParams {
    /// The card key, as `card_id` in `hylla_board_get`, or for a card-pinned
    /// agent in `hylla_card_get`'s reply. A card-pinned agent's is set by its
    /// policy and names only its own card. The orchestrator may
    /// give the whole key or the start of one, when no other key starts the
    /// same way.
    pub card_id: String,
    /// `true` also returns the card's comments, questions and outcomes.
    /// Without it they are left out, keeping their `counts`, its own text and
    /// `parent_card_id`, and `threads_omitted` says so: one card's thread can
    /// be far larger than the card. Read one entry with
    /// `hylla_board_entry_get`. Omitted: `false`.
    #[serde(default)]
    pub include_threads: Option<bool>,
    /// `true` also gives the card's `position`: its place in its column, counted from 0.
    /// Counting it reads every card in that column. Without it, `pinned`,
    /// `saved_order_index` and `updated_seq` still order the column. Omitted: `false`.
    #[serde(default)]
    pub include_position: Option<bool>,
}

impl CardGetParams {
    /// Whether the read returns the card's thread: only when asked.
    pub(crate) fn includes_threads(&self) -> bool {
        self.include_threads == Some(true)
    }
}

/// `hylla_board_entry_get` input. The entry is named `entry_id`, never
/// `node_id`: a lagom mint pins `node_id` to a node-bound spawn's one corpus
/// node, which would overwrite the entry a caller names.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardEntryGetParams {
    /// The entry's node id: a comment, question, answer or outcome, as
    /// `node_id` in a board search reason or a card read, or a channel
    /// event's `item_id`.
    pub entry_id: String,
}

/// `hylla_card_children` input. The card is named `card_key`, never
/// `card_id`, so a lagom ceiling keeps it with no card pin.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CardChildrenParams {
    /// The parent card's key. The orchestrator may give the whole key or the
    /// start of exactly one key; a card-pinned agent names its own card.
    pub card_key: String,
    /// The most children one page returns, at least 1; more are reported as
    /// `truncated` with a `next_cursor`. Omitted: every child.
    #[serde(default)]
    pub limit: Option<u32>,
    /// The `next_cursor` of the page before. Refused when that child is no
    /// longer one of this card's children.
    #[serde(default)]
    pub cursor: Option<String>,
}

/// `hylla_card_ask` input.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CardWriteParams {
    /// The card key; pinned by policy.
    pub card_id: String,
    /// The author; pinned by policy.
    pub agent_id: String,
    /// The question, in Markdown.
    pub body: String,
    /// What the question links to, as [`LINKS_DOC`] says.
    #[serde(default)]
    #[schemars(description = LINKS_DOC)]
    pub links: Vec<LinkWire>,
}

/// `hylla_card_comment` and `hylla_card_outcome` input.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CardNoteParams {
    /// A card-pinned agent's card, set by its policy; it must be the card this
    /// serve is pinned to. The orchestrator leaves it out.
    pub card_id: Option<String>,
    /// A card-pinned agent's author, set by its policy; it must be the agent
    /// this serve is pinned to. The orchestrator leaves it out.
    pub agent_id: Option<String>,
    /// The card to write on, as `card_id` in `hylla_board_get`, or for a
    /// card-pinned agent in `hylla_card_get`'s reply. The orchestrator must
    /// name one. A card-pinned agent may leave it out, and can name only its
    /// own card.
    pub card_key: Option<String>,
    /// Who writes. The orchestrator must give it. A card-pinned agent writes
    /// as its pinned agent and can name no one else.
    pub author: Option<String>,
    /// The text, in Markdown.
    pub body: String,
    /// One of the board's declared entry labels (`hylla_board_columns` lists
    /// them), shown with the entry and in its notification. Omitted: none.
    #[serde(default)]
    pub label: Option<String>,
    /// What the text links to, as [`LINKS_DOC`] says.
    #[serde(default)]
    #[schemars(description = LINKS_DOC)]
    pub links: Vec<LinkWire>,
}

/// `hylla_card_comment` input: a note that may also be an escalation.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CardCommentParams {
    /// A card-pinned agent's card, set by its policy; it must be the card this
    /// serve is pinned to. The orchestrator leaves it out.
    pub card_id: Option<String>,
    /// A card-pinned agent's author, set by its policy; it must be the agent
    /// this serve is pinned to. The orchestrator leaves it out.
    pub agent_id: Option<String>,
    /// The card to write on, as `card_id` in `hylla_board_get`, or for a
    /// card-pinned agent in `hylla_card_get`'s reply. The orchestrator must
    /// name one. A card-pinned agent may leave it out, and can name only its
    /// own card.
    pub card_key: Option<String>,
    /// Who writes. The orchestrator must give it. A card-pinned agent writes
    /// as its pinned agent and can name no one else.
    pub author: Option<String>,
    /// The text, in Markdown.
    pub body: String,
    /// Orchestrator only: `true` sends the comment as an escalation, which
    /// also puts the card back on top of its column. Refused on an archived
    /// card, and written as `developer`.
    #[serde(default)]
    pub escalate: bool,
    /// One of the board's declared entry labels, shown with the comment and
    /// in its notification. Omitted: none.
    #[serde(default)]
    pub label: Option<String>,
    /// `false` records the comment without notifying anyone. Omitted: it
    /// notifies as a comment does. An escalation always notifies.
    #[serde(default)]
    pub notify: Option<bool>,
    /// Who the comment is for, as [`RECIPIENTS_DOC`] says.
    #[serde(default)]
    #[schemars(description = RECIPIENTS_DOC)]
    pub to: Vec<String>,
    /// What the text links to, as [`LINKS_DOC`] says.
    #[serde(default)]
    #[schemars(description = LINKS_DOC)]
    pub links: Vec<LinkWire>,
}

/// What `to` means on every board write that takes it, served as that
/// argument's description.
const RECIPIENTS_DOC: &str = "Refused on a serve pinned to one card. Who it is for, by session name: the name a `hylla serve --board-channel <name>` was started with, e.g. [\"planner\"]; \"developer\" names the person. Each named session gets it over its board channel. The developer's phone is told only when this is omitted or names \"developer\"; omitted, it is for the developer alone, as before. Refused before anything is written: a name holding anything but lowercase ASCII letters, digits, '-', '_' and '.' (as --board-channel), one listed twice, the writer's own name, a name no session or person on the board has, or a session that ran and is not running now (its name's lock file is there and no serve holds it): that refusal is recipient-not-alive and names every such name; send again when they are back, or pick someone else. A name with no lock file, as a serve pinned to a card takes none, is sent to.";

impl CardCommentParams {
    fn into_note(self) -> (CardNoteParams, NoteSend) {
        let note = CardNoteParams {
            card_id: self.card_id,
            agent_id: self.agent_id,
            card_key: self.card_key,
            author: self.author,
            body: self.body,
            label: self.label,
            links: Vec::new(),
        };
        let send = NoteSend {
            escalate: self.escalate,
            notify: self.notify,
            to: self.to,
            links: self.links,
        };
        (note, send)
    }
}

/// How a comment is sent: as an escalation, quietly, or to named sessions, and what it links.
#[derive(Debug, Default)]
struct NoteSend {
    escalate: bool,
    notify: Option<bool>,
    to: Vec<String>,
    links: Vec<LinkWire>,
}

/// `hylla_board_get` input. Every filter is optional; together they keep only
/// cards that pass all of them, and `filtered` counts what each left out.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardGetParams {
    /// Explicit card cap, applied after the filters; omitted reads every
    /// card. A cut is reported as `truncated` and `filtered.cut_by_limit`.
    pub limit: Option<u32>,
    /// `true` also returns archived cards, each marked `archived`.
    #[serde(default)]
    pub include_archived: bool,
    /// Only cards in one of these columns. A run's card is in the column its
    /// body holds. An empty list matches no card. Omitted: every column.
    pub columns: Option<Vec<String>>,
    /// Only these cards: each a whole key, or the start of exactly one key.
    /// One that matches no card, or the start of several, refuses the read.
    /// `filtered.on_board` and `filtered.archived` are then absent, because no other
    /// card is read. Naming an archived card without `include_archived` refuses the read.
    /// Omitted: every card.
    pub card_ids: Option<Vec<String>>,
    /// Only cards whose `updated_seq` is greater than this: pass the highest
    /// `updated_seq` an earlier read returned to get what changed since.
    pub changed_since: Option<i64>,
    /// `true` also returns every card's comments, questions and outcomes.
    /// Without it they are left out, keeping their `counts`, and
    /// `filtered.threads_omitted` says so. Read one entry with
    /// `hylla_board_entry_get`. Omitted: `false`.
    pub include_threads: Option<bool>,
    /// `true` also gives each card's `position`: its place in its column, counted from 0.
    /// Counting it reads every card in the columns of the cards returned. Without it,
    /// `pinned`, `saved_order_index` and `updated_seq` still order a column. Omitted: `false`.
    #[serde(default)]
    pub include_position: Option<bool>,
}

impl BoardGetParams {
    /// Whether the read returns each card's thread: only when asked.
    pub(crate) fn includes_threads(&self) -> bool {
        self.include_threads == Some(true)
    }
}

/// `hylla_card_move` input.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CardMoveParams {
    /// The card's key, as `card_id` in `hylla_board_get`.
    pub card_key: String,
    /// Who moves it.
    pub author: String,
    /// A declared board column; its own column to reorder within it.
    pub column: String,
    /// Where in the column, counted from 0 at the top; past the end is the end. It saves the
    /// column's whole order as it then stands: each card keeps that place until its next
    /// activity. To get the places, first read with `include_position: true`. Omitted: a
    /// card entering the column arrives on top, and one already there stays.
    #[serde(default)]
    pub position: Option<u32>,
    /// What [`ASK_DOC`] says.
    #[serde(default)]
    #[schemars(description = ASK_DOC)]
    pub ask: Option<bool>,
}

/// `hylla_card_pin` input.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CardPinParams {
    /// The card's key, as `card_id` in `hylla_board_get`.
    pub card_key: String,
    /// Who pins it.
    pub author: String,
    /// `true` pins it to the top of its column; `false` unpins it.
    pub pinned: bool,
}

/// `hylla_card_edit` input.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CardEditParams {
    /// The card's key, as `card_id` in `hylla_board_get`.
    pub card_key: String,
    /// Who edits it.
    pub author: String,
    /// The card's `version` as last read; a card changed since is refused as
    /// `drift`. Omitted: the card as it is now.
    #[serde(default)]
    pub version: Option<String>,
    /// The new title, one line. Omitted: unchanged.
    #[serde(default)]
    pub title: Option<String>,
    /// The new text, in Markdown. Omitted: unchanged.
    #[serde(default)]
    pub body: Option<String>,
    /// The card's links, replacing the ones it has: `[]` removes them all, and omitted keeps
    /// them. Each as [`LINKS_DOC`] says.
    #[serde(default)]
    #[schemars(description = EDIT_LINKS_DOC)]
    pub links: Option<Vec<LinkWire>>,
    /// Who the card itself goes to now, e.g. ["planner"], replacing who it
    /// went to; `[]` sends it to no one. Omitted: unchanged. Given on its
    /// own, never with title, body or links. Each name added is told once,
    /// by the card itself, naming who added them, and sees the whole thread;
    /// each name removed hears nothing more. A line in the thread says who
    /// changed what.
    #[serde(default)]
    pub to: Option<Vec<String>>,
    /// Who besides the card's author may change its title and text, e.g.
    /// ["librarian"], replacing who could; `[]` names no one. Omitted:
    /// unchanged. Given on its own. Only the card's author names editors;
    /// an editor cannot name more, and the person's own cards name none. A
    /// line in the thread says who changed what. On system cards only the
    /// developer or a live orch can clear old names; none can be added.
    #[serde(default)]
    pub editors: Option<Vec<String>>,
    /// Give an agent card to the project permanently. True alone, with no other edit.
    /// Only an orch writing under its live claim may do this through MCP.
    #[serde(default)]
    pub make_project_owned: bool,
}

/// `hylla_card_outline` input.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CardOutlineParams {
    /// The card's key, as `card_id` in `hylla_board_get`.
    pub card_key: String,
}

/// `hylla_card_patch` input.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CardPatchParams {
    /// The card's key, as `card_id` in `hylla_board_get`.
    pub card_key: String,
    /// Who edits it.
    pub author: String,
    /// The card's `version` as last read, from `hylla_card_outline` or `hylla_card_get`. A
    /// card changed since, even only moved, is refused as `drift`. Required: a patch never
    /// splices into text its caller did not read.
    pub version: String,
    /// The new title, one line. Omitted: unchanged.
    #[serde(default)]
    pub title: Option<String>,
    /// Changes to the text, each naming one unit `hylla_card_outline` gave.
    #[serde(default)]
    #[schemars(description = PATCH_OPS_DOC)]
    pub ops: Vec<PatchOpWire>,
    /// Links that join the card, each under a key it does not hold yet.
    #[serde(default)]
    #[schemars(description = LINKS_ADD_DOC)]
    pub links_add: Vec<LinkWire>,
    /// Keys of links that go.
    #[serde(default)]
    #[schemars(description = LINKS_REMOVE_DOC)]
    pub links_remove: Vec<String>,
}

/// One change to a card's text, by the unit it names.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PatchOpWire {
    /// What it does to the unit.
    pub op: PatchOpKind,
    /// The unit, as `hylla_card_outline` gave it.
    pub unit: PatchUnitWire,
    /// The new text: in place of the unit's bytes for `replace`, beside them for an insert.
    /// Refused on `remove`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// What one patch op does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PatchOpKind {
    /// The unit's bytes become `text`, ending on a line break when the unit's did.
    Replace,
    /// `text` goes at the unit's end byte, on a line of its own.
    InsertAfter,
    /// `text` goes at the unit's start byte, on a line of its own.
    InsertBefore,
    /// The unit's bytes go.
    Remove,
}

/// A unit's address.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PatchUnitWire {
    /// Its `region_hash`.
    pub region_hash: String,
    /// Its lines, as `start_line` and `end_line` in the outline: needed when two units hold
    /// the same text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<PatchLines>,
}

/// A unit's first and last line, 1-based.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PatchLines {
    /// First line.
    pub start: usize,
    /// Last line.
    pub end: usize,
}

/// What `ops` means on `hylla_card_patch`.
const PATCH_OPS_DOC: &str = "Changes to the text, applied together against the text as read, so line numbers never shift between ops. Each names a unit from hylla_card_outline by unit.region_hash, and unit.lines {start, end} when two units hold the same text. A unit is exactly its start_byte..end_byte, so a paragraph inside a list item is not the item. op replace puts text in place of those bytes; a unit that ends on its line break, as a paragraph or heading does, keeps one, added when the text lacks it, and a table row takes the text as given; insert_after and insert_before put text at the unit's end or start byte, on a line of its own; remove takes those bytes out, and a table row's line break with it, and takes no text. A hash no unit holds (its text changed) is refused as unit-conflict, one several units hold without lines as unit-ambiguous, and two ops on the same bytes as unit-overlap; any refusal writes nothing.";
/// What `links_add` means.
const LINKS_ADD_DOC: &str = "Links that join the card, each a key and target as links on hylla_card_edit takes them. A key the card keeps is refused as link-key-taken; every link not named in links_remove stays exactly as stored. Every link in the list must be named in the text. Every ./ref/ link in the text must have a key in the list. A write that breaks either rule is refused.";
/// What `links_remove` means.
const LINKS_REMOVE_DOC: &str = "Keys of links that go. A key the card does not hold is refused as link-key-unknown. This is the way to drop a link to a card whose work is still open. Every link in the list must be named in the text. Every ./ref/ link in the text must have a key in the list. A write that breaks either rule is refused.";

/// `hylla_card_outline` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CardOutlineOutput {
    /// The card's key.
    pub card_id: String,
    /// The card's version these units are of: pass it to `hylla_card_patch`.
    pub version: String,
    /// Every unit of the card's text, in order; a unit inside another, as a paragraph in a
    /// list item, comes after it.
    pub units: Vec<CardUnitDto>,
}

/// One unit of a card's text.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CardUnitDto {
    /// What it is, such as `paragraph`, `list_item` or `pipe_table_row`.
    pub kind: String,
    /// 1-based line of its first byte.
    pub start_line: usize,
    /// 1-based line of its last byte, so a unit ending on its line break ends on that line.
    pub end_line: usize,
    /// First byte.
    pub start_byte: usize,
    /// The byte after its last one; a paragraph or heading's line break is its own, a
    /// table row's is its table's.
    pub end_byte: usize,
    /// What a patch names it by: bage's hash of exactly its bytes.
    pub region_hash: String,
}

/// What `links` means on `hylla_card_edit`.
const EDIT_LINKS_DOC: &str = "The card's links, replacing the ones it has: [] removes them all, and omitted keeps them. Give each a key and write [label](./ref/<key>) in the text where it goes. target.kind is card (card_id: its key, the card_id hylla_board_get returns, as is the card_id hylla_card_get returns; a card may link itself), comment (node_id of a comment, question, answer or outcome), file (path: absolute; lines: {start, end}, omitted for the whole file; branch: only when the folder's git HEAD is on no branch, naming the branch it is compared with) or person (name of someone on the card, or named in this item's to). A file link attaches the file to the card, pinned to the commit HEAD is at in its folder (or to its bytes when no commit holds it); no other commit can be named, and whoever opens it in Hylla is asked first whether they trust the file. A person link is a mention and sends nothing: only to sends. Leaving out a link to a card whose work is still open, neither archived nor in a column board.settled declares, is refused as link-drop-open; drop such a link by its key with hylla_card_patch links_remove. Every link in the list must be named in the text. Every ./ref/ link in the text must have a key in the list. A write that breaks either rule is refused.";

/// `hylla_card_style` input.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CardStyleParams {
    /// The card's key, as `card_id` in `hylla_board_get`.
    pub card_key: String,
    /// Who sets it.
    pub author: String,
    /// One of the board's declared card kinds; `""` clears it. Omitted:
    /// unchanged.
    #[serde(default)]
    pub kind: Option<String>,
    /// One of the board's colours; `""` clears it. Omitted: unchanged.
    #[serde(default)]
    pub colour: Option<String>,
}

/// `hylla_card_reparent` input.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CardReparentParams {
    /// The card's key, as `card_id` in `hylla_board_get`.
    pub card_key: String,
    /// Who moves it.
    pub author: String,
    /// The key of the card to put it under; `""` takes it out from under its
    /// parent.
    pub parent_card_key: String,
    /// The card's `version` as last read; a card changed since is refused as
    /// `drift`. Omitted: the card as it is now.
    #[serde(default)]
    pub version: Option<String>,
}

/// `hylla_card_history` input.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CardHistoryParams {
    /// The card's key, as `card_id` in `hylla_board_get`.
    pub card_key: String,
}

/// `hylla_board_columns` input; it takes none.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardColumnsParams {}

/// `hylla_board_column_change` input.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardColumnChangeParams {
    /// The change to make.
    pub change: ColumnChangeWire,
    /// The `node_id` of the person's answer approving exactly this change:
    /// an answer written by the person, beginning with "yes", to a question
    /// whose text names the change (its action, then each column and new
    /// value, in order). One answer approves one change.
    pub approved_by: String,
    /// Who makes the change: the agent asking, never the person.
    pub author: String,
}

/// One change to the board's columns, named by `action`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum ColumnChangeWire {
    /// A new column after every other.
    Add {
        /// The id cards store.
        name: String,
        /// The words the board shows; omitted shows the name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    /// New words for a column; omitted shows its name.
    Rename {
        /// The column.
        name: String,
        /// The words the board shows.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    /// Every column, once each, in its new order.
    Reorder {
        /// Column names, first to last.
        names: Vec<String>,
    },
    /// Hides a column from the board.
    Hide {
        /// The column.
        name: String,
    },
    /// Shows a hidden column again.
    Show {
        /// The column.
        name: String,
    },
    /// Gives a column one of the board's colours; omitted clears it.
    Colour {
        /// The column.
        name: String,
        /// One of the board's colours.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        colour: Option<String>,
    },
    /// Removes a column that holds no card.
    Remove {
        /// The column.
        name: String,
    },
}

impl From<ColumnChangeWire> for hylla_work::ColumnChange {
    fn from(wire: ColumnChangeWire) -> Self {
        match wire {
            ColumnChangeWire::Add { name, label } => Self::Add { name, label },
            ColumnChangeWire::Rename { name, label } => Self::Rename { name, label },
            ColumnChangeWire::Reorder { names } => Self::Reorder { names },
            ColumnChangeWire::Hide { name } => Self::Hide { name, hidden: true },
            ColumnChangeWire::Show { name } => Self::Hide {
                name,
                hidden: false,
            },
            ColumnChangeWire::Colour { name, colour } => Self::Colour { name, colour },
            ColumnChangeWire::Remove { name } => Self::Remove { name },
        }
    }
}

/// The board's columns after `hylla_board_column_change`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoardColumnChangeOutput {
    /// Every column, in display order.
    pub columns: Vec<ColumnDto>,
}

/// A declared ownership boundary for archive and restore calls.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ArchiveReach {
    /// Only cards created by this channel's identity.
    Own,
}

/// `hylla_card_archive` and `hylla_card_unarchive` input.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CardArchiveParams {
    /// The card's key, as `card_id` in `hylla_board_get`.
    pub card_key: String,
    /// Who archives or restores it.
    pub author: String,
    /// An ownership limit pinned by the session's declared ceiling; absent means unrestricted.
    #[serde(default)]
    pub archive_reach: Option<ArchiveReach>,
}

/// `hylla_card_delete` input.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CardDeleteParams {
    /// The card's key, as `card_id` in `hylla_board_get`.
    pub card_key: String,
    /// The card's `version` as `hylla_board_get` or `hylla_card_get` returned
    /// it. A card changed since is refused as `drift`, and text that was never a
    /// version of the card as `version-unknown`.
    pub version: String,
    /// The `node_id` of every comment, question, answer and outcome on the
    /// card as that read returned them. A thread leaving out an entry is refused
    /// as `drift`, so nothing is deleted unread. One naming an entry not on the
    /// card, or empty while the card has entries, is refused as
    /// `thread-not-as-read`, and one naming an entry twice as
    /// `thread-entry-repeated`.
    pub thread: Vec<String>,
}

/// The plan and optional execution result of archive cleanup.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ArchivePurgeOutput {
    /// Whether the call planned without mutation.
    pub dry_run: bool,
    /// Selected keys and kept reasons.
    pub plan: serde_json::Value,
    /// Temporal close result; absent on a dry run.
    pub closed: Option<serde_json::Value>,
    /// Reversible quarantine report; absent on a dry run.
    pub cleanup: Option<serde_json::Value>,
    /// A post-commit cleanup failure; closed rows remain explicitly reported.
    pub cleanup_error: Option<String>,
}

/// Declared preservation for an orchestrator's bulk archive cleanup.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ArchivePurgeParams {
    /// Current or historical card authors whose cards must remain open.
    pub keep_authors: Vec<String>,
    /// Thread authors whose participation also preserves a card; empty when omitted.
    #[serde(default)]
    pub keep_commenters: Vec<String>,
    /// Full card keys or eight-hex prefixes to preserve.
    pub keep_keys: Vec<String>,
    /// Required explicit choice: true plans only; false executes the planned selection.
    pub dry_run: bool,
    /// Exact selection_hash from the reviewed dry run; required for execution.
    pub expected_selection: Option<String>,
    /// Absolute project root whose declared attachment files may be quarantined.
    pub project: String,
}

/// `hylla_assignment_set` input.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AssignmentSetParams {
    /// The card's key, as `card_id` in `hylla_board_get`. Required, unless
    /// `close_handle` or `repair_row` is given, which refuse it.
    #[serde(default)]
    pub card_key: Option<String>,
    /// Who writes it.
    pub author: String,
    /// Which duty, where one card holds several. Omitted: the card's one.
    #[serde(default)]
    pub duty: Option<String>,
    /// Who answers for it, by board name. Omitted: no one yet, which the
    /// queue reports.
    #[serde(default)]
    pub owner: Option<String>,
    /// Who does it, by board name. Omitted: unstaffed, which the queue reports.
    #[serde(default)]
    pub assignee: Option<String>,
    /// Its place in the queue, lowest first. Omitted: none yet, which the
    /// queue reports.
    #[serde(default)]
    pub rank: Option<u32>,
    /// A state the `board.queue` setting declares. With `close_handle` or
    /// `repair_row`, one that finishes a row.
    pub state: String,
    /// What must finish first: a card's key or `node_id`, or the `node_id` of
    /// an assignment or a question on a card you can read. A blocker no longer
    /// on the board may be named only to keep it on a row that holds it; leaving
    /// one out clears it, and `gone_blockers_cleared` says so. Omitting `blocked_by`
    /// clears visible blockers. Send them again to keep them on takeover.
    #[serde(default)]
    pub blocked_by: Vec<String>,
    /// The full scope of the duty. A new row requires it. Omit it on an update
    /// to keep the stored text. `close_handle` and `repair_row` refuse it.
    #[serde(default)]
    pub scope: Option<String>,
    /// The `version` you read, to write over it. Omitted: a first write. Either
    /// way, one that is not what is there is refused as `drift`.
    #[serde(default)]
    pub version: Option<String>,
    /// A `close_handle` from `hidden_rows` in `hylla_board_holes`: finishes that row
    /// and keeps all it holds. It goes with `author` and `state` and no other argument,
    /// and only the queue's holder, on a serve holding that name, may write it. The reply
    /// names no key, duty or note, and what waits on the row is released as by any finish.
    /// A handle changes with every write of its row, and one gone stale, or naming
    /// anything else, gets one refusal that says nothing of what it named.
    #[serde(default)]
    pub close_handle: Option<String>,
    /// The id of a row that cannot be read, as a failed push or the serve's log names
    /// it: writes a new version of that row, finished in `state` and carrying nothing
    /// it cannot read, keeps the old version as history and tells no one who held it.
    /// It goes with `author` and `state` and no other argument, and only the queue's
    /// holder, on a serve holding that name, may write it. The reply names nothing of the
    /// row, what waits on it is released as by any finish, and `queue_push_failed` says
    /// if that could not finish. An id naming a row that reads, or naming nothing, gets
    /// one refusal that says nothing more. A row only a newer build can read may be
    /// blanked by a repair: its old bytes stay closed, and no tool restores them.
    #[serde(default)]
    pub repair_row: Option<String>,
}

impl AssignmentSetParams {
    /// Whether this says more of a row than its writer and state. A write by handle or
    /// by a bad row's id takes nothing else, since its writer may not be told, or nothing
    /// can read, what that row holds.
    fn names_more_than_a_finish(&self) -> bool {
        self.card_key.is_some()
            || self.duty.is_some()
            || self.owner.is_some()
            || self.assignee.is_some()
            || self.rank.is_some()
            || !self.blocked_by.is_empty()
            || self.scope.is_some()
            || self.version.is_some()
    }
}

/// One assignment, as a write or a read returns it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AssignmentOutput {
    /// Its own id, which a blocker names. Absent for a close by `close_handle`, since
    /// the id embeds its card's key.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assignment_id: Option<String>,
    /// The key of the card it is on. Absent for a close by `close_handle`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub card_id: Option<String>,
    /// Which duty, where one card holds several.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duty: Option<String>,
    /// Who answers for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// Who does it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assignee: Option<String>,
    /// Its place in the queue, lowest first.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rank: Option<u32>,
    /// Its declared state.
    pub state: String,
    /// What must finish first, by node id: those you can see.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub blocked_by: Vec<String>,
    /// How many others are named that you cannot see, finished or not: private,
    /// or no longer on the board. Absent when none are.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocked_out_of_sight: Option<usize>,
    /// For a write: how many blockers no longer on the board it stopped naming.
    /// Nothing can say they finished, so this write is what ended their wait.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gone_blockers_cleared: Option<usize>,
    /// For `repair_row`: why what waits on the row was not all told. The repair stands,
    /// and the next write or look tells what this left out. Absent when all of it was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queue_push_failed: Option<String>,
    /// For `repair_row` alone: what a repair can cost, said with every repair, since
    /// this build cannot tell a row it cannot read from one a newer build can.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repair_warning: Option<String>,
    /// For a write that finishes the row: why the queue moves no card that finish frees,
    /// since its declared column takes no card. The write stands, and what it freed is
    /// handed over where its card stands.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queue_warning: Option<String>,
    /// Why its assignee stopped it, as they said.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Who stopped it, while its state says stop: its assignee, or whoever last
    /// wrote a stopping state on it. Its assignee can clear only a stop it set
    /// itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held_by: Option<String>,
    /// When and why it was handed to its assignee; absent until it was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handed_over: Option<QueueOfferDto>,
    /// The full scope of the duty. Absent for a close by `close_handle`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// This version: name it to write over it.
    pub version: String,
    /// Who wrote this version.
    pub author: String,
    /// When, RFC 3339 in UTC.
    pub at: String,
}

/// What a reply to `repair_row` says of the risk it took.
const REPAIR_WARNING: &str = "A row only a newer build can read may be blanked by a repair: its \
                              old bytes stay closed, and no tool restores them.";

/// What the reader of an assignment may be told. An assignment blocker's id
/// embeds its card's key, so a private blocker's id alone would name that card.
struct BlockerSight<'a> {
    sight: &'a Sight,
    head: &'a WorkHead,
}

impl AssignmentOutput {
    fn of(
        card_id: String,
        read: hylla_work::Assignment,
        reader: &BlockerSight<'_>,
    ) -> Result<Self, WorkError> {
        let mut blocked_by = Vec::new();
        let mut out_of_sight = 0;
        for blocker in &read.record.blocked_by {
            if hylla_work::sees_blocker(reader.sight, reader.head, blocker)? {
                blocked_by.push(blocker.to_string());
            } else {
                out_of_sight += 1;
            }
        }
        Ok(Self {
            assignment_id: Some(read.id.to_string()),
            card_id: Some(card_id),
            duty: read.record.duty,
            owner: read.record.owner,
            assignee: read.record.assignee,
            rank: read.record.rank,
            state: read.record.state,
            blocked_by,
            blocked_out_of_sight: (out_of_sight > 0).then_some(out_of_sight),
            gone_blockers_cleared: None,
            queue_push_failed: None,
            repair_warning: None,
            queue_warning: None,
            note: read.record.note,
            held_by: read.record.held_by,
            handed_over: read.record.offer.map(|offer| QueueOfferDto {
                // A second event system's names; card refactor-one-core-after-dogfood-2026-11-05.
                cause: match offer.cause {
                    hylla_settings::QueueTrigger::Assigned => "assigned",
                    hylla_settings::QueueTrigger::Available => "available",
                    hylla_settings::QueueTrigger::Finished => "finished",
                    hylla_settings::QueueTrigger::Released => "released",
                    hylla_settings::QueueTrigger::OwedCheck => "owed_check",
                }
                .to_owned(),
                by: offer.by,
                at: offer.at,
                line: offer.line.to_string(),
                event: offer.event.to_string(),
                generation: offer.generation.to_string(),
            }),
            scope: Some(read.scope),
            version: read.version.to_string(),
            author: read.author.as_str().to_owned(),
            at: read.record.at,
        })
    }

    /// What a close by handle says of the row it finished: where it stands and who
    /// wrote that, and nothing a reader who may not see the row could learn it by.
    fn closed(read: hylla_work::Assignment) -> Self {
        Self {
            assignment_id: None,
            card_id: None,
            duty: None,
            owner: None,
            assignee: None,
            rank: None,
            state: read.record.state,
            blocked_by: Vec::new(),
            blocked_out_of_sight: None,
            gone_blockers_cleared: None,
            queue_push_failed: None,
            repair_warning: None,
            queue_warning: None,
            note: None,
            held_by: None,
            handed_over: None,
            scope: None,
            version: read.version.to_string(),
            author: read.author.as_str().to_owned(),
            at: read.record.at,
        }
    }

    /// `read`, naming its card by the card's key.
    fn of_node(read: hylla_work::Assignment, reader: &BlockerSight<'_>) -> Result<Self, WorkError> {
        let card = read
            .record
            .card
            .as_str()
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_owned();
        Self::of(card, read, reader)
    }
}

/// When and why work was handed over.
#[derive(Debug, Serialize, JsonSchema)]
pub struct QueueOfferDto {
    /// The event: `assigned`, `available`, `finished` or `released`.
    pub cause: String,
    /// Who made it happen.
    pub by: String,
    /// When, RFC 3339 in UTC.
    pub at: String,
    /// The node id of the addressed line that carries it.
    pub line: String,
    /// The node id of the recorded event, which the line's `caused_by` names.
    pub event: String,
    /// The assignment version this handover carried. An edit since leaves it,
    /// so a line still unread says which version it spoke of.
    pub generation: String,
}

/// `hylla_board_next` input; it takes none.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardNextParams {}

/// `hylla_board_available` input; it takes none.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardAvailableParams {}

/// `hylla_assignment_report` input.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AssignmentReportParams {
    /// `assignment_id` from `hylla_board_next`.
    pub assignment_id: String,
    /// `version` from `hylla_board_next`; one that is not there is refused as
    /// `drift`.
    pub version: String,
    /// A state the `board.queue` setting declares. Report a start with the state it
    /// declares as active: the queue's line handing the work over names it. A state the
    /// setting does not declare is refused, and the refusal lists them.
    pub state: String,
    /// Why, required for a state that stops the work.
    #[serde(default)]
    pub note: Option<String>,
}

/// Why one assignment cannot be handed over now.
#[derive(Debug, Serialize, JsonSchema)]
pub struct QueueWaitDto {
    /// The assignment.
    pub assignment: AssignmentOutput,
    /// `blocked`, `held`, `no_rank`, `not_eligible`, `archived`, `card_gone`,
    /// `finished` or `undeclared_state`.
    pub why: String,
    /// For `blocked`: the node ids of what must finish first, those you can see.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub blocked_by: Vec<String>,
    /// For `blocked`: how many others block it that you cannot see.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocked_out_of_sight: Option<usize>,
    /// For `blocked`: how many blockers are no longer on the board. Nothing can
    /// say they finished, so the work waits until a write stops naming them;
    /// their ids are not named, since nothing left proves they were not private.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocked_gone: Option<usize>,
    /// For `not_eligible`, its column; for `held` and `undeclared_state`, its
    /// state.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// `hylla_board_next` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoardNextOutput {
    /// `current`: you are on it. `next`: do this next. `waiting`: nothing can
    /// be handed to you; `waiting` says why for each.
    pub status: String,
    /// Who was asked about: this serve's channel name.
    pub who: String,
    /// The assignment, for `current` and `next`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assignment: Option<AssignmentOutput>,
    /// Each of your assignments that cannot be handed over, lowest rank first.
    /// Empty with `waiting`: nothing is assigned to you.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub waiting: Vec<QueueWaitDto>,
}

impl BoardNextOutput {
    fn of(
        who: &str,
        next: hylla_work::NextWork,
        reader: &BlockerSight<'_>,
    ) -> Result<Self, WorkError> {
        use hylla_work::{NextWork, QueueWait};
        let ids = |ids: Vec<NodeId>| ids.iter().map(ToString::to_string).collect::<Vec<_>>();
        let (status, assignment, waiting) = match next {
            NextWork::Current(on) => ("current", Some(on), Vec::new()),
            NextWork::Next(next) => ("next", Some(next), Vec::new()),
            NextWork::Waiting(rows) => ("waiting", None, rows),
        };
        Ok(Self {
            status: status.to_owned(),
            who: who.to_owned(),
            assignment: assignment
                .map(|row| AssignmentOutput::of_node(row, reader))
                .transpose()?,
            waiting: waiting
                .into_iter()
                .map(|(assignment, wait)| {
                    let (why, blocked_by, blocked_out_of_sight, blocked_gone, detail) = match wait {
                        QueueWait::Blocked {
                            by,
                            out_of_sight,
                            gone,
                        } => (
                            "blocked",
                            ids(by),
                            Some(out_of_sight),
                            (!gone.is_empty()).then_some(gone.len()),
                            None,
                        ),
                        QueueWait::Held { state, .. } => {
                            ("held", Vec::new(), None, None, Some(state))
                        }
                        QueueWait::NoRank => ("no_rank", Vec::new(), None, None, None),
                        QueueWait::NotEligible { column } => {
                            ("not_eligible", Vec::new(), None, None, column)
                        }
                        QueueWait::Archived => ("archived", Vec::new(), None, None, None),
                        QueueWait::CardGone => ("card_gone", Vec::new(), None, None, None),
                        QueueWait::Finished => ("finished", Vec::new(), None, None, None),
                        QueueWait::UndeclaredState { state } => {
                            ("undeclared_state", Vec::new(), None, None, Some(state))
                        }
                    };
                    Ok::<_, WorkError>(QueueWaitDto {
                        assignment: AssignmentOutput::of_node(assignment, reader)?,
                        why: why.to_owned(),
                        blocked_by,
                        blocked_out_of_sight,
                        blocked_gone,
                        detail,
                    })
                })
                .collect::<Result<Vec<_>, _>>()?,
        })
    }
}

/// `hylla_board_holes` input; it takes none, because it is never capped.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardHolesParams {}

/// The stored fact or observation one finding depends on.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoardHoleSourceDto {
    /// `column`, `first_author`, `assignment`, `last_placement`,
    /// `holder_observation`, `pending`, `signal`, `no_actual_signal` or `offer`.
    pub kind: String,
    /// The node it points at, where it points at one: the card, the unread item,
    /// the signal, or the line that made the offer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    /// For `last_placement`: the card's last version.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// For `last_placement`: the write that closed that version.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub closed_at: Option<i64>,
}

impl From<hylla_work::HoleSource> for BoardHoleSourceDto {
    fn from(source: hylla_work::HoleSource) -> Self {
        use hylla_work::HoleSource as S;
        let (kind, node, version, closed_at) = match source {
            S::Column => ("column", None, None, None),
            S::FirstAuthor => ("first_author", None, None, None),
            S::Assignment => ("assignment", None, None, None),
            S::LastPlacement {
                card,
                version,
                closed_at,
            } => (
                "last_placement",
                Some(card),
                Some(version.to_string()),
                Some(write_number(closed_at)),
            ),
            S::HolderObservation => ("holder_observation", None, None, None),
            S::Pending { item } => ("pending", Some(item), None, None),
            S::Signal { node } => ("signal", Some(node), None, None),
            S::NoActualSignal { offer } => ("no_actual_signal", Some(offer), None, None),
            S::Offer { line } => ("offer", Some(line), None, None),
        };
        Self {
            kind: kind.to_owned(),
            node: node.map(|id: NodeId| id.to_string()),
            version,
            closed_at,
        }
    }
}

/// One reason to escalate. Overlapping reasons stay separate rows.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoardHoleDto {
    /// `unassigned`, `unowned`, `unstaffed`, `no_rank`, `rank_tied`, `card_gone`,
    /// `undeclared_state`, `gone`, `quiet`, `no_signal`, `not_started` or
    /// `queue_name`.
    pub state: String,
    /// The key of the card it is on.
    pub card_id: String,
    /// The assignment, for every state but `unassigned`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assignment_id: Option<String>,
    /// Which duty, where one card holds several.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duty: Option<String>,
    /// Who answers for it, by current name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// Who does it, by current name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assignee: Option<String>,
    /// What the finding depends on.
    pub source: BoardHoleSourceDto,
    /// When that source happened; absent for a structural fact or a lock read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_at: Option<String>,
    /// When this read observed it.
    pub observed_at: String,
    /// The assignment's owner, else the one name the queue's `holds_by` escalates
    /// to: its first entry that names one name, by its current name.
    pub escalate_to: String,
}

impl From<hylla_work::QueueHole> for BoardHoleDto {
    fn from(hole: hylla_work::QueueHole) -> Self {
        use hylla_work::HoleState as S;
        let state = match hole.state {
            S::Unassigned => "unassigned",
            S::Unowned => "unowned",
            S::Unstaffed => "unstaffed",
            S::NoRank => "no_rank",
            S::RankTied => "rank_tied",
            S::CardGone => "card_gone",
            S::UndeclaredState => "undeclared_state",
            S::Gone => "gone",
            S::Quiet => "quiet",
            S::NoSignal => "no_signal",
            S::NotStarted => "not_started",
            S::QueueName => "queue_name",
        };
        Self {
            state: state.to_owned(),
            card_id: hole.card_key,
            assignment_id: hole.assignment_id.map(|id| id.to_string()),
            duty: hole.duty,
            owner: hole.owner,
            assignee: hole.assignee,
            source: hole.source.into(),
            source_at: hole.source_at,
            observed_at: hole.observed_at,
            escalate_to: hole.escalate_to,
        }
    }
}

/// An observation this read could not make. It asserts neither health nor
/// absence.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoardHoleUnknownDto {
    /// The key of the card it is on.
    pub card_id: String,
    /// The assignment it is about.
    pub assignment_id: String,
    /// `holder`, `actual_write_or_ack` or `pending_received`.
    pub observation: String,
    /// When this read tried.
    pub observed_at: String,
    /// The assignment's owner, else the one name the queue's `holds_by` escalates
    /// to: its first entry that names one name, by its current name.
    pub escalate_to: String,
}

impl From<hylla_work::UnknownEvidence> for BoardHoleUnknownDto {
    fn from(unknown: hylla_work::UnknownEvidence) -> Self {
        use hylla_work::MissingObservation as M;
        let observation = match unknown.observation {
            M::Holder => "holder",
            M::ActualWriteOrAck => "actual_write_or_ack",
            M::PendingReceived => "pending_received",
        };
        Self {
            card_id: unknown.card_key,
            assignment_id: unknown.assignment_id.to_string(),
            observation: observation.to_owned(),
            observed_at: unknown.observed_at,
            escalate_to: unknown.escalate_to,
        }
    }
}

/// A row on a deleted card you may not see, which only a close can end. It names no
/// key, duty, assignee, note or title.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoardHiddenRowDto {
    /// `card_gone_out_of_sight`.
    pub kind: String,
    /// What `close_handle` of `hylla_assignment_set` takes. It changes with every write
    /// of the row, so read this again if a close is refused.
    pub close_handle: String,
    /// When this read observed it.
    pub observed_at: String,
}

impl From<hylla_work::HiddenRow> for BoardHiddenRowDto {
    fn from(row: hylla_work::HiddenRow) -> Self {
        let kind = match row.kind {
            hylla_work::HiddenRowKind::CardGoneOutOfSight => "card_gone_out_of_sight",
        };
        Self {
            kind: kind.to_owned(),
            close_handle: row.close_handle.to_string(),
            observed_at: row.observed_at,
        }
    }
}

/// `hylla_board_holes` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoardHolesOutput {
    /// The write this read was pinned at. It is the board's own write number, so
    /// it moves with every write, seen or not.
    pub snapshot: i64,
    /// Every defect visible to you.
    pub rows: Vec<BoardHoleDto>,
    /// What could not be observed for the work you can see.
    pub unknown_evidence: Vec<BoardHoleUnknownDto>,
    /// For the queue's holder, on a serve holding that name: one entry for each row
    /// on a deleted card it may not see. Empty for any other serve.
    pub hidden_rows: Vec<BoardHiddenRowDto>,
    /// True when this serve does not hold the queue's holder's name, so an empty
    /// `hidden_rows` says nothing about whether any exist.
    pub hidden_rows_withheld: bool,
}

/// `hylla_board_queue` input.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardQueueParams {
    /// Include the scope of each visible duty. Omitted or false: no scope field.
    #[serde(default)]
    pub include_scope: bool,
    /// How many rows a page holds. Omitted: every row you can see. A cut is
    /// reported as `truncated` with a `next_cursor`.
    #[serde(default)]
    pub limit: Option<u32>,
    /// The `next_cursor` of the page before.
    #[serde(default)]
    pub cursor: Option<String>,
}

/// One duty as the queue holds it, joined to its card.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoardQueueRowDto {
    /// Its own id, which a blocker names.
    pub assignment_id: String,
    /// This version: name it to write over it.
    pub version: String,
    /// The key of the card it is on.
    pub card_id: String,
    /// The card's exact version this row was read against, or the last version
    /// when `card_on_board` is false.
    pub card_version: String,
    /// False when the card is no longer on the board.
    pub card_on_board: bool,
    /// Which duty, where one card holds several.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duty: Option<String>,
    /// Who answers for it, by current name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// Who does it, by current name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assignee: Option<String>,
    /// Its place in the queue, lowest first.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rank: Option<u32>,
    /// Its declared state, as stored.
    pub state: String,
    /// What must finish first, by node id: those you can see, finished or not.
    pub blocked_by: Vec<String>,
    /// How many others are named that you cannot see.
    pub blocked_out_of_sight: usize,
    /// Why its assignee stopped it, as they said.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Who stopped it, by current name, while its state says stop.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held_by: Option<String>,
    /// Who started it by their own report, by current name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_by: Option<String>,
    /// The scope at this row's version, only when requested.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
}

/// `hylla_board_queue` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoardQueueOutput {
    /// The write this page was read at, the same on every page of one drain. It
    /// is the board's own write number, so it moves with every write, seen or not.
    pub snapshot: i64,
    /// Always `bounded_by_sight`: these are the rows you may see, and hidden
    /// duties are neither named nor counted, so no count here conserves them.
    pub coverage: String,
    /// In assignment id order.
    pub rows: Vec<BoardQueueRowDto>,
    /// Whether rows you can see remain after this page.
    pub truncated: bool,
    /// Pass as `cursor` for the next page; present only when `truncated`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// What this read can observe of one session: a lock state, unread items and a
/// fresh proof of life. A failed read becomes Unknown, so one session's bad row
/// costs its own evidence and not the whole answer, and its cause goes to the log.
fn hole_evidence(
    head: &WorkHead,
    current: &str,
    dir: Option<&std::path::Path>,
    declared: &QueueDeclared,
    delivery: &hylla_settings::BoardDeliverySettings,
    now: time::OffsetDateTime,
) -> hylla_work::HoleEvidence {
    use hylla_work::Observed;
    let names = declared.names.all_names_of(current);
    let quiet = time::Duration::seconds(i64::from(declared.queue.quiet_seconds));
    let pending = Author::new(current)
        .and_then(|who| {
            crate::board_channel::unreceived_items(
                head,
                &who,
                &names,
                &declared.sight,
                Some(delivery),
            )
        })
        .unwrap_or_else(|error| {
            tracing::warn!(%error, session = current, "pending items could not be read");
            Observed::Unknown
        });
    let last_write_or_ack =
        hylla_work::queue_holes::fresh_signal(head, &names, &declared.sight, now, quiet)
            .unwrap_or_else(|error| {
                tracing::warn!(%error, session = current, "activity could not be read");
                Observed::Unknown
            });
    hylla_work::HoleEvidence {
        read_at: Some(head.at()),
        holder: dir.map_or(Observed::Unknown, |dir| {
            hylla_work::queue_holder::observe_session_holder(dir, &names).evidence()
        }),
        last_write_or_ack,
        pending,
    }
}

/// `hylla_card_ack` input. The card is named `card_key`, never `card_id`:
/// the gate pins every kept tool declaring `card_id` to a card, which the
/// orchestrator's ceiling never carries.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CardAckParams {
    /// The card the item is on: the event's `card_id`.
    pub card_key: String,
    /// The item read: the event's `item_id`.
    pub item_id: String,
}

/// Named items to acknowledge together, after every item passes validation.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CardAckBatchParams {
    pub items: Vec<CardAckParams>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CardAckBatchOutput {
    pub items: Vec<CardAckOutput>,
}

/// Pending items belong only to this serve's declared channel identity.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardPendingParams {
    pub limit: Option<u32>,
    pub cursor: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct BoardPendingItem {
    pub card_id: String,
    pub item_id: String,
    pub delivered: bool,
    pub received: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct BoardPendingOutput {
    /// Present when validated receipt routing is unavailable and reads use the fallback.
    pub receipt_projection_warning: Option<String>,
    pub items: Vec<BoardPendingItem>,
    /// Exact total only for a complete scan from the beginning; otherwise null.
    pub total: Option<usize>,
    pub truncated: bool,
    pub next_cursor: Option<String>,
}

/// What `hylla_card_ack` left in place.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CardAckOutput {
    /// Card key.
    pub card_id: String,
    /// The item acknowledged.
    pub item_id: String,
    /// Who acknowledged it: this serve's channel author.
    pub recipient: String,
    /// The receipt node.
    pub receipt_id: String,
    /// When it was received, RFC 3339 in UTC: this call's time, or the first
    /// call's when it was acknowledged before.
    pub at: String,
    /// `false` when it was acknowledged before and nothing was written.
    pub written: bool,
}

/// What `hylla_card_delete` closed.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CardDeleteOutput {
    /// Card key.
    pub card_id: String,
    /// Card node id.
    pub node_id: String,
    /// The card and every node of its thread, each closed.
    pub nodes_closed: Vec<String>,
    /// Edges closed with them.
    pub edges_closed: usize,
    /// The snapshot they closed at; a read pinned before it still sees them.
    pub closed_at: i64,
    /// The card's duties still open, by node id: rows that could not be read, or
    /// every duty when the queue's step after the delete did not run.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub assignments_left: Vec<String>,
    /// The card's duties the delete ended, by node id: each is kept, in the queue's
    /// finished state.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub duties_ended: Vec<String>,
    /// Why the queue's step after the delete failed, or a row on the board it could
    /// not read. The delete stands, the duties it did not end are in
    /// `assignments_left`, and an agent holding that work may not be told when it
    /// is freed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queue_push_failed: Option<String>,
}

/// A card's board state after a move, archive, unarchive, pin, edit or style.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CardStateOutput {
    /// Card key.
    pub card_id: String,
    /// Card node id.
    pub node_id: String,
    /// Its column now.
    pub column: String,
    /// Whether the default board read hides it.
    pub archived: bool,
    /// Whether it is pinned to the top of its column.
    pub pinned: bool,
    /// Its declared kind, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Its colour, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub colour: Option<String>,
    /// Its version now.
    pub version: String,
    /// Who wrote this version.
    pub author: String,
    /// Present when the card entered a column declared to need the developer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub needs_you: Option<NeedsYouOutput>,
    /// Why what a move, an archive or a restore released was not pushed to the
    /// agents it held. The write stands, and each of them is handed its work by
    /// its next event.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queue_push_failed: Option<String>,
    /// Present when who runs under a name an edit of who the card goes to
    /// added could not be checked; the write is stored then. An added name that
    /// ran and is not running now (its lock file there and free) refuses the edit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_held: Option<NotHeldOutput>,
}

/// A move's operation result, separate from the card version's authorship.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CardMoveOutput {
    /// The card version after the move.
    #[serde(flatten)]
    pub state: CardStateOutput,
    /// Who requested this move, including a no-op.
    pub actor: String,
    /// Whether the move wrote a column change or an order and history line.
    pub changed: bool,
    /// The duties this move finished in its own write, by id: this serve's own
    /// unfinished work on the card, moved to a releasing column such as Done.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished: Option<Vec<String>>,
    /// The cards under this card that its move into the queue's declared column moved
    /// there in its own write, by id, in the order they moved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entered: Option<Vec<String>>,
    /// What the queue left undone beside this move, which stands: its declared column
    /// takes no card, so no card moved into it, or the free cards under this card could not
    /// be moved with it, and why.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queue_warning: Option<String>,
}

/// One declared column as an agent reads it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ColumnDto {
    /// The id a card's `column` holds and every tool takes.
    pub name: String,
    /// The words the board shows for it; absent shows the name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Display order, ascending.
    pub position: i64,
    /// A card entering it asks the developer.
    pub needs_human: bool,
    /// The person has hidden it from the board.
    pub hidden: bool,
    /// Its cards are the person's alone: no agent reads them or puts a card
    /// there.
    pub private: bool,
    /// Its colour, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub colour: Option<String>,
}

impl From<hylla_settings::BoardColumnDecl> for ColumnDto {
    fn from(c: hylla_settings::BoardColumnDecl) -> Self {
        Self {
            name: c.name,
            label: c.label,
            position: c.position,
            needs_human: c.needs_human,
            hidden: c.hidden,
            private: c.private,
            colour: c.colour,
        }
    }
}

/// One declared card kind or entry label.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TagDto {
    /// The id a card or entry stores and every tool takes.
    pub name: String,
    /// The words shown for it; absent shows the name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Its colour, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub colour: Option<String>,
}

/// `hylla_board_columns` output: the board's declarations, all the user's.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoardColumnsOutput {
    /// Every column, in display order.
    pub columns: Vec<ColumnDto>,
    /// The kinds a card may be.
    pub card_kinds: Vec<TagDto>,
    /// The labels a thread entry may carry.
    pub entry_labels: Vec<TagDto>,
    /// The colours the board offers.
    pub colours: Vec<String>,
    /// Whether the person shows the Archived lane.
    pub archived_lane_shown: bool,
    /// Changing any of these is the person's: an agent asks them on the board.
    pub changed_by: String,
}

/// One stored version of a card.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CardVersionDto {
    /// The version's id.
    pub version: String,
    /// Who wrote it.
    pub author: String,
    /// Its title.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Its text.
    pub body: String,
    /// Its column.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<String>,
    /// Archived in this version.
    pub archived: bool,
    /// Pinned in this version.
    pub pinned: bool,
    /// Its kind.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Its colour.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub colour: Option<String>,
    /// The `work.db` write it was made at.
    pub written_seq: i64,
    /// The write that replaced it; absent for the version now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaced_seq: Option<i64>,
}

/// `hylla_card_history` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CardHistoryOutput {
    /// Card key.
    pub card_id: String,
    /// The versions this read shows, oldest first.
    pub versions: Vec<CardVersionDto>,
    /// How many stored versions this read left out, each whole, because its
    /// column is private. Privacy is the column's flag read now, so a column
    /// made public later shows its old versions. This counts only what this
    /// read left out: 0 does not mean nothing private was ever written. A
    /// shown version keeps its own `written_seq` and `replaced_seq`.
    pub withheld: usize,
    /// The lines the board wrote for each change to the card (a move, pin,
    /// style, archive or restore, edit, re-parent or recipients change),
    /// oldest first, each of kind `board_change` with its `change`. No card or
    /// board read carries them in the thread; this is where they are read.
    /// Each reads as `hylla_board_entry_get` reads it, so what the card's
    /// private era hid stays hidden. Empty while the card reads as in a column
    /// private to the person.
    pub board_changes: Vec<WorkEntryDto>,
}

/// The question that makes a card answerable once it enters a column declared
/// to need the developer. It is an ordinary question on the card, so it is
/// answered, pushed and listed exactly as one.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NeedsYouOutput {
    /// Node id of the card's question about itself, open or answered.
    pub question_id: String,
    /// `true` when this call asked it; `false` when the card had already
    /// raised one, open or answered, so nothing new was asked or pushed.
    pub raised: bool,
    /// The push; absent when nothing was raised.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notify: Option<NotifyOutcome>,
}

/// A pointer to one corpus node. Give `path_id` or `uuid`, never both.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CorpusRefWire {
    /// Artifact the node lives in.
    pub artifact_id: String,
    /// Branch it lives on.
    pub branch: String,
    /// Path id shared by every version, rooted at `<artifact_id>@<branch>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path_id: Option<String>,
    /// Uuid of one version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uuid: Option<String>,
}

impl CorpusRefWire {
    fn parse(self) -> Result<CorpusRef, WorkError> {
        let bad = |reason: String| WorkError::InvalidRef { reason };
        let target = match (self.path_id, self.uuid) {
            (Some(p), None) => CorpusTarget::PathId(p),
            (None, Some(u)) => CorpusTarget::Uuid(
                uuid::Uuid::parse_str(&u).map_err(|_| bad(format!("uuid {u:?} is not a uuid")))?,
            ),
            (Some(_), Some(_)) => return Err(bad("give path_id or uuid, not both".to_owned())),
            (None, None) => return Err(bad("give path_id or uuid".to_owned())),
        };
        CorpusRef::new(self.artifact_id, self.branch, target)
    }

    fn of(r: &CorpusRef) -> Self {
        let (path_id, uuid) = match r.target() {
            CorpusTarget::PathId(p) => (Some(p), None),
            CorpusTarget::Uuid(u) => (None, Some(u.to_string())),
        };
        Self {
            artifact_id: r.artifact_id().to_owned(),
            branch: r.branch().to_owned(),
            path_id,
            uuid,
        }
    }
}

/// One link an item carries beside its text: the text holds `[label](./ref/<key>)`, and this says
/// what `key` points at. The keys must match the references in the text.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LinkWire {
    /// Unique within the item: 1 to 64 ASCII letters, digits, `-` or `_`.
    pub key: String,
    /// What it points at.
    pub target: LinkTargetWire,
}

/// What a link points at, as an agent names it.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum LinkTargetWire {
    /// A board card, by its key (`card_id` in `hylla_board_get`, or for a card-pinned agent in
    /// `hylla_card_get`'s reply).
    Card {
        /// The card's key.
        card_id: String,
    },
    /// A comment, question, answer or outcome, by its `node_id`.
    Comment {
        /// The entry's node id.
        node_id: String,
    },
    /// A file on this machine. It is attached to the card, pinned to the commit its folder's git
    /// `HEAD` is at, or to its bytes when no commit holds it, so the link always shows the lines
    /// it was made on. No other commit can be named: a link is to the file as the agent sees it.
    File {
        /// Absolute path.
        path: String,
        /// The lines; omitted for the whole file.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lines: Option<LinkSpan>,
        /// The branch "changed since" compares with, used only when the folder's git `HEAD` is
        /// on no branch; such a link naming none is refused. It never changes the commit pinned.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        branch: Option<String>,
    },
    /// Someone on the card, or named in the item's `to`, by the name they write under. A
    /// mention: it sends nothing; only `to` sends.
    Person {
        /// Their name.
        name: String,
    },
}

/// A range of lines, 1-based and inclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LinkSpan {
    /// The first line; the file's first line is 1.
    #[schemars(range(min = 1))]
    pub start: u32,
    /// The last line, not before `start`.
    #[schemars(range(min = 1))]
    pub end: u32,
}

/// One link an item carries, as an agent reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct LinkDto {
    /// The key the text's `./ref/<key>` names.
    pub key: String,
    /// What it points at.
    pub target: LinkTargetDto,
}

/// What a stored link points at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LinkTargetDto {
    /// A board card.
    Card {
        /// Its key.
        card_id: String,
        /// Its node id.
        node_id: String,
    },
    /// A comment, question, answer or outcome, and the card it is on.
    Comment {
        /// Its node id.
        node_id: String,
        /// The key of the card it is on; absent on a link stored before
        /// links named it, or when that card is gone.
        #[serde(skip_serializing_if = "Option::is_none")]
        card_id: Option<String>,
    },
    /// A file, through the attachment that pins it.
    File {
        /// The attachment, as in `attachments`.
        attachment_id: String,
        /// The lines; absent for the whole file.
        #[serde(skip_serializing_if = "Option::is_none")]
        lines: Option<LinkSpan>,
    },
    /// A person or an agent.
    Person {
        /// Their board identity.
        id: String,
        /// The name the board knows them by now; absent when it knows none.
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// Something the caller may not see: the link is there,
    /// and nothing of what it points at is said.
    Unseen,
}

/// What `links` means on every board write that takes it, served as that argument's description.
const LINKS_DOC: &str = "Links beside the text. Give each a key and write [label](./ref/<key>) in the text where it goes. target.kind is card (card_id: its key, and your own card's is the card_id hylla_card_get returns; a card may link itself once it is made), comment (node_id of a comment, question, answer or outcome), file (path: absolute; lines: {start, end}, omitted for the whole file; branch: only when the folder's git HEAD is on no branch, naming the branch it is compared with) or person (name of someone on the card, or named in this item's to). A file link attaches the file to the card, pinned to the commit HEAD is at in its folder (or to its bytes when no commit holds it); no other commit can be named. So it always shows the lines linked; whoever opens it in Hylla is asked first whether they trust the file. A person link is a mention and sends nothing: only to sends. A comment link reads back with the card_id of the card it is on. Every link is checked before anything is written. Every link in the list must be named in the text. Every ./ref/ link in the text must have a key in the list. A write that breaks either rule is refused.";

/// What `ask` means on a create and on a move, served as that argument's description.
/// The switch sits beside the rule it gates, a card entering a `needs_human` column
/// asks, and moves with that rule when the core takes it (constitution rule
/// shared-the-core-daemon-owns-all-back-end-logic).
const ASK_DOC: &str = "false enters a column declared needs_human without asking the developer: no question is raised and nothing is pushed. Whoever to names still gets the card. false records nothing: a card that never asked still asks once when it later enters such a column with ask omitted, and a question the card already raised stays as it is. Omitted or true: the card asks as the column declares, once; true never asks again a card whose own question is open or answered, or one already in the column. It changes nothing in any other column.";

/// `hylla_card_create` input.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CardCreateParams {
    /// Card key; a retry with the same key is refused, not duplicated.
    /// Omitted mints a fresh one.
    pub card_id: Option<String>,
    /// Who is posting it.
    pub author: String,
    /// A declared board column.
    pub column: String,
    /// Short title, shown as written.
    pub title: String,
    /// Full text, in Markdown.
    pub body: String,
    /// Corpus nodes it concerns.
    #[serde(default)]
    pub refs: Vec<CorpusRefWire>,
    /// Work node ids it concerns.
    #[serde(default)]
    pub work_refs: Vec<String>,
    /// Key of the board card this one belongs to, e.g. the decision a lane's
    /// card carries out. Fixed at creation.
    pub parent_card_id: Option<String>,
    /// Absolute paths of files on this machine to attach. Each is recorded by
    /// path, size and hash: a file inside the project where it lies, any
    /// other as a copy saved in the project's attachments folder. A path that
    /// is not a readable file, or a copy that fails, refuses the whole call
    /// before anything is written.
    #[serde(default)]
    pub attachments: Vec<String>,
    /// Who the card is for, as [`RECIPIENTS_DOC`] says.
    #[serde(default)]
    #[schemars(description = RECIPIENTS_DOC)]
    pub to: Vec<String>,
    /// What the text links to, as [`LINKS_DOC`] says. No one is on a card before it is made,
    /// so a new card tags no one.
    #[serde(default)]
    #[schemars(description = LINKS_DOC)]
    pub links: Vec<LinkWire>,
    /// What [`ASK_DOC`] says.
    #[serde(default)]
    #[schemars(description = ASK_DOC)]
    pub ask: Option<bool>,
}

/// `hylla_card_attach` input.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CardAttachParams {
    /// The card's key, as `card_id` in `hylla_board_get`.
    pub card_key: String,
    /// Node id of a comment, question, answer or outcome on the card to
    /// attach to; omitted attaches to the card itself.
    pub target_id: Option<String>,
    /// Who attaches them.
    pub author: String,
    /// Absolute paths of files on this machine. Recorded by path, size and
    /// hash: a file inside the project where it lies, any other as a copy
    /// saved in the project's attachments folder.
    pub paths: Vec<String>,
}

/// One attached file: a reference, never a copy.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct AttachmentDto {
    /// Node id of the attachment; the only handle that reads its bytes.
    pub attachment_id: String,
    /// Last path segment.
    pub file_name: String,
    /// Absolute path on the machine that attached it.
    pub path: String,
    /// Size in bytes when attached.
    pub size: u64,
    /// Lowercase hex SHA-256 when attached.
    pub sha256: String,
    /// Media type, e.g. `image/png`.
    pub media_type: String,
    /// Who attached it.
    pub author: String,
    /// The file this one is a marked copy of: the person marked it up to show
    /// what must change. Absent for a file that is not a copy.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copy_of: Option<CopyOfDto>,
    /// What a link pinned the file to: the commit it is read from, or its bytes when no commit
    /// held it. Absent for a file attached without a link.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pin: Option<AttachmentPinDto>,
}

/// What a linked file is pinned to, so a reader sees the exact bytes the link shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AttachmentPinDto {
    /// Read from this commit of its repository, never from disk.
    Commit {
        /// The commit `HEAD` was at when the link was made, 40 hex digits.
        commit: String,
        /// The branch the link was made on.
        branch: String,
    },
    /// No commit held the file, so its bytes as attached are what the link shows.
    Content,
}

impl AttachmentPinDto {
    fn of(file: &hylla_work::AttachmentFile) -> Option<Self> {
        Some(match file.pinned()? {
            hylla_work::LinkPin::Git { commit, branch, .. } => Self::Commit {
                commit: commit.clone(),
                branch: branch.clone(),
            },
            hylla_work::LinkPin::Content { .. } => Self::Content,
        })
    }
}

/// The file a marked copy was made from, on the same card.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct CopyOfDto {
    /// Node id of the original attachment.
    pub attachment_id: String,
    /// The original's last path segment.
    pub file_name: String,
}

/// `hylla_card_attach` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CardAttachOutput {
    /// Card key.
    pub card_id: String,
    /// Node the files hang on.
    pub target_id: String,
    /// The attachments written.
    pub attachments: Vec<AttachmentDto>,
}

/// `hylla_question_ask` input.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QuestionAskParams {
    /// Card key the question hangs on.
    pub card_id: String,
    /// Who asks.
    pub author: String,
    /// One line: what a notification shows. Markdown.
    pub title: String,
    /// The full explanation, in Markdown.
    pub body: String,
    /// Corpus nodes it concerns.
    #[serde(default)]
    pub refs: Vec<CorpusRefWire>,
    /// Work node ids it concerns.
    #[serde(default)]
    pub work_refs: Vec<String>,
    /// Absolute paths of files on this machine to attach to the question.
    /// Recorded by path, size and hash: a file inside the project where it
    /// lies, any other as a copy saved in the project's attachments folder.
    /// A path that is not a readable file, or a copy that fails, refuses the
    /// whole call before anything is written.
    #[serde(default)]
    pub attachments: Vec<String>,
    /// Who the question is for, as [`RECIPIENTS_DOC`] says.
    #[serde(default)]
    #[schemars(description = RECIPIENTS_DOC)]
    pub to: Vec<String>,
    /// What the title and explanation link to, as [`LINKS_DOC`] says.
    #[serde(default)]
    #[schemars(description = LINKS_DOC)]
    pub links: Vec<LinkWire>,
}

/// A reply that is itself a question.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FollowUpParams {
    /// One line: what a notification shows.
    pub title: String,
    /// Corpus nodes it concerns.
    #[serde(default)]
    pub refs: Vec<CorpusRefWire>,
    /// Work node ids it concerns.
    #[serde(default)]
    pub work_refs: Vec<String>,
}

/// `hylla_question_answer` input.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QuestionAnswerParams {
    /// Node id of the question.
    pub question_id: String,
    /// Who replies.
    pub author: String,
    /// The answer, or the follow-up question's full text, in Markdown.
    pub body: String,
    /// Present: record the reply as a new question linked to this one, which
    /// stays open. Absent: answer it; a question takes one answer.
    pub follow_up: Option<FollowUpParams>,
    /// What the reply links to, as [`LINKS_DOC`] says.
    #[serde(default)]
    #[schemars(description = LINKS_DOC)]
    pub links: Vec<LinkWire>,
}

/// A reply written by `hylla_question_answer`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ReplyOutput {
    /// Node id of the reply.
    pub node_id: String,
    /// `work.answer` or `work.question`.
    pub kind: String,
    /// The question replied to.
    pub question_id: String,
    /// Who replied.
    pub author: String,
    /// The push for a follow-up question; absent for an answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notify: Option<NotifyOutcome>,
    /// Why what the answer released was not pushed to the agents it held. The
    /// answer stands, and each of them is handed its work by its next event.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queue_push_failed: Option<String>,
    /// Present when the asker is not running now (the reply is stored and
    /// reaches the next session that takes the name), or when who runs under
    /// the name could not be checked. The reply is stored either way.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_held: Option<NotHeldOutput>,
}

/// A node written by a card tool.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CardWriteOutput {
    /// Deterministic node id.
    pub node_id: String,
    /// Key the id was derived from.
    pub key: String,
    /// Work node kind token.
    pub kind: String,
    /// The card it hangs on.
    pub card_id: String,
    /// Who wrote it.
    pub author: String,
    /// The push for a question to the developer, or for a comment someone
    /// other than him wrote; absent for other writes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notify: Option<NotifyOutcome>,
    /// Present when a created card landed in a column declared to need the
    /// developer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub needs_you: Option<NeedsYouOutput>,
    /// Present when who runs under the names written to could not be checked;
    /// the write is stored then. A name that ran and is not running now (its
    /// lock file there and free) refuses the write.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_held: Option<NotHeldOutput>,
}

/// What the core told the sender of a stored write about its names: a reply's
/// asker not running now, or that who runs could not be checked.
#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct NotHeldOutput {
    /// Each such name. Empty when who runs could not be checked, or when the
    /// note names each name itself.
    pub names: Vec<String>,
    /// What that means for the write.
    pub note: String,
}

impl NotHeldOutput {
    /// What `sent` tells the sender, as [`hylla_work::Addressed::told`] says it.
    fn told(sent: &hylla_work::Addressed) -> Option<Self> {
        sent.told().map(|(names, note)| Self { names, note })
    }
}

/// What `sent` tells the sender, as [`hylla_work::Addressed::told`] says it;
/// a lock that could not be read is logged.
fn told_logged(tool: &'static str, sent: &hylla_work::Addressed) -> Option<NotHeldOutput> {
    if let Some(why) = &sent.unread {
        tracing::warn!(
            ?why,
            tool,
            "who runs under the names written to could not be read"
        );
    }
    NotHeldOutput::told(sent)
}

/// Whom a checked write goes to, and what its sender is told.
struct Reached {
    /// The current names it is stored for.
    to: Vec<String>,
    /// What the sender is told beside the write; `None` when nothing.
    not_held: Option<NotHeldOutput>,
}

/// `hylla_board_batch` input: board writes applied in order.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardBatchParams {
    /// Who writes every item.
    pub author: String,
    /// The writes, applied in this order; a later item may name a card an
    /// earlier one creates.
    pub items: Vec<BoardBatchItem>,
}

/// One board write. Each takes the arguments of its single tool, with the
/// card named `card_key`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum BoardBatchItem {
    /// As hylla_card_create.
    Create {
        /// Card key; omitted mints a fresh one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        card_key: Option<String>,
        /// A declared board column.
        column: String,
        /// Short title.
        title: String,
        /// Full text.
        body: String,
        /// Corpus nodes it concerns.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        refs: Vec<CorpusRefWire>,
        /// Work node ids it concerns.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        work_refs: Vec<String>,
        /// Key of the board card this one belongs to.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent_card_key: Option<String>,
        /// Who it is for.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[schemars(description = RECIPIENTS_DOC)]
        to: Vec<String>,
        /// What its text links to.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[schemars(description = LINKS_DOC)]
        links: Vec<LinkWire>,
        /// Whether it asks the developer.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(description = ASK_DOC)]
        ask: Option<bool>,
    },
    /// As hylla_card_move.
    Move {
        /// The card's key.
        card_key: String,
        /// A declared board column.
        column: String,
        /// Where in the column, counted from 0 at the top; omitted arrives on top. It saves
        /// the column's whole order, as `hylla_card_move` says. To get the places, first
        /// read with `include_position: true`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        position: Option<u32>,
        /// Whether it asks the developer.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(description = ASK_DOC)]
        ask: Option<bool>,
    },
    /// As hylla_card_archive.
    Archive {
        /// The card's key.
        card_key: String,
    },
    /// As hylla_card_unarchive.
    Unarchive {
        /// The card's key.
        card_key: String,
    },
    /// As hylla_question_ask.
    Ask {
        /// The card's key.
        card_key: String,
        /// One line: what a notification shows.
        title: String,
        /// The full explanation.
        body: String,
        /// Corpus nodes it concerns.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        refs: Vec<CorpusRefWire>,
        /// Work node ids it concerns.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        work_refs: Vec<String>,
        /// Who it is for.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[schemars(description = RECIPIENTS_DOC)]
        to: Vec<String>,
        /// What its title and explanation link to.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[schemars(description = LINKS_DOC)]
        links: Vec<LinkWire>,
    },
    /// As hylla_card_comment.
    Comment {
        /// The card's key; it may be one an earlier item creates.
        card_key: String,
        /// Free text.
        body: String,
        /// `true` sends it as an escalation, which also puts the card back on
        /// top of its column. Refused on an archived card, and written as
        /// `developer`.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        escalate: bool,
        /// A declared entry label.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        /// `false` notifies no one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        notify: Option<bool>,
        /// Who it is for.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[schemars(description = RECIPIENTS_DOC)]
        to: Vec<String>,
        /// What its text links to.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[schemars(description = LINKS_DOC)]
        links: Vec<LinkWire>,
    },
    /// As hylla_card_outcome.
    Outcome {
        /// The card's key; it may be one an earlier item creates.
        card_key: String,
        /// Free text.
        body: String,
        /// A declared entry label.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        /// What its text links to.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[schemars(description = LINKS_DOC)]
        links: Vec<LinkWire>,
    },
    /// As hylla_card_attach.
    Attach {
        /// The card's key; it may be one an earlier item creates.
        card_key: String,
        /// Node id of a comment, question, answer or outcome already on the
        /// card to attach to; omitted attaches to the card itself.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_id: Option<String>,
        /// Absolute paths of files on this machine. Recorded by path, size and
        /// hash: a file inside the project where it lies, any other as a copy
        /// saved in the project's attachments folder. A path that is not a
        /// readable file refuses the whole batch before anything is written.
        paths: Vec<String>,
    },
    /// As hylla_card_patch: the card's title, its text by unit and its links by key.
    Edit {
        /// The card's key.
        card_key: String,
        /// The card's `version` as last read; a card changed since is refused as `drift`.
        version: String,
        /// The new title, one line.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        /// Changes to the text, as `ops` on hylla_card_patch.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[schemars(description = PATCH_OPS_DOC)]
        patch: Vec<PatchOpWire>,
        /// Links that join the card.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[schemars(description = LINKS_ADD_DOC)]
        links_add: Vec<LinkWire>,
        /// Keys of links that go.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[schemars(description = LINKS_REMOVE_DOC)]
        links_remove: Vec<String>,
    },
    /// As hylla_card_ack: records that this serve's session read one item addressed to it.
    Ack {
        /// The card the item is on: the event's `card_id`.
        card_key: String,
        /// The item read: the event's `item_id`.
        item_id: String,
    },
}

impl BoardBatchItem {
    /// The single tool this item does the work of.
    fn tool(&self) -> &'static str {
        match self {
            Self::Create { .. } => "hylla_card_create",
            Self::Move { .. } => "hylla_card_move",
            Self::Archive { .. } => "hylla_card_archive",
            Self::Unarchive { .. } => "hylla_card_unarchive",
            Self::Ask { .. } => "hylla_question_ask",
            Self::Comment { .. } => "hylla_card_comment",
            Self::Outcome { .. } => "hylla_card_outcome",
            Self::Attach { .. } => "hylla_card_attach",
            Self::Edit { .. } => "hylla_card_patch",
            Self::Ack { .. } => "hylla_card_ack",
        }
    }
}

/// `hylla_card_batch` input: writes onto the pinned card, applied in order.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CardBatchParams {
    /// The card key; pinned by policy.
    pub card_id: String,
    /// The author; pinned by policy.
    pub agent_id: String,
    /// The writes, applied in this order.
    pub items: Vec<CardBatchItem>,
}

/// One write onto the pinned card.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum CardBatchItem {
    /// As hylla_card_comment.
    Comment {
        /// Free text.
        body: String,
        /// What the text links to.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[schemars(description = LINKS_DOC)]
        links: Vec<LinkWire>,
    },
    /// As hylla_card_ask.
    Ask {
        /// Free text.
        body: String,
        /// What the text links to.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[schemars(description = LINKS_DOC)]
        links: Vec<LinkWire>,
    },
    /// As hylla_card_outcome.
    Outcome {
        /// Free text.
        body: String,
        /// What the text links to.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[schemars(description = LINKS_DOC)]
        links: Vec<LinkWire>,
    },
}

impl CardBatchItem {
    fn parts(&self) -> (&'static str, WorkNodeKind, &str, &[LinkWire]) {
        match self {
            Self::Comment { body, links } => {
                ("hylla_card_comment", WorkNodeKind::Comment, body, links)
            }
            Self::Ask { body, links } => ("hylla_card_ask", WorkNodeKind::Question, body, links),
            Self::Outcome { body, links } => {
                ("hylla_card_outcome", WorkNodeKind::Outcome, body, links)
            }
        }
    }
}

/// What one batch item's single tool returns.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum BatchItemResult {
    /// A created card, question, comment or outcome.
    Written(CardWriteOutput),
    /// A move, including an explicit no-op.
    Moved(CardMoveOutput),
    /// An archived or unarchived card.
    State(CardStateOutput),
    /// Files attached to a card or to something on it.
    Attached(CardAttachOutput),
    /// An item recorded as read.
    Acked(CardAckOutput),
}

/// Where one batch item got to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BatchItemStatus {
    /// Its write landed.
    Landed,
    /// Its card write landed; the question asking the developer about the
    /// card did not.
    Partial,
    /// Nothing of it landed.
    Failed,
    /// Not run: an earlier item stopped the batch.
    NotAttempted,
}

/// Why one batch item did not land.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BatchItemError {
    /// The code its single tool refuses with.
    pub hylla_error: String,
    /// What happened.
    pub message: String,
}

/// One item's outcome.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BatchItemOutcome {
    /// Its place in `items`.
    pub index: usize,
    /// The single tool it did the work of.
    pub tool: String,
    /// Where it got to.
    pub status: BatchItemStatus,
    /// What its single tool returns; present when it landed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<BatchItemResult>,
    /// Why it did not land; present when it failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<BatchItemError>,
}

/// A batch's result: one outcome per item, in order.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BatchOutput {
    /// Every item's outcome.
    pub items: Vec<BatchItemOutcome>,
}

/// What the push did. A failed push never fails the call: the question is
/// already on the board.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NotifyOutcome {
    /// `sent`, `disabled`, `off`, `archived`, `elsewhere` or `failed`.
    pub status: NotifyStatus,
    /// Why it failed; for `sent`, present only when the board could not
    /// record that the question was pushed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Push result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum NotifyStatus {
    /// The sink accepted it.
    Sent,
    /// The declaration turns pushes off; nothing was sent.
    Disabled,
    /// The developer turned phone notices for board questions and comments
    /// off; nothing was sent.
    Off,
    /// The card is archived, so the board does not show it and a tap would
    /// find nothing; nothing was sent, and the comment is in its stored thread.
    Archived,
    /// `to` names other sessions and not the developer: each named session
    /// gets it over its board channel, and nothing went to his phone.
    Elsewhere,
    /// The push failed; `error` says why.
    Failed,
}

/// What one board push says and opens: a question to the developer, or a
/// comment someone else wrote.
struct BoardPush<'a> {
    heading: hylla_notify::NotifyHeading,
    /// The one line under the heading.
    title: std::borrow::Cow<'a, str>,
    /// The node a tap opens on the phone's board.
    opens: &'a NodeId,
}

impl<'a> BoardPush<'a> {
    /// A push cannot render Markdown, so the question's title goes as plain
    /// words: a link in it by its label.
    fn question(question: &'a WorkNode) -> Self {
        Self {
            heading: hylla_notify::NotifyHeading::Question,
            title: hylla_work::plain_words(question.title.as_deref().unwrap_or_default()).into(),
            opens: &question.id,
        }
    }
}

/// Pushes one board notice to every declared sink: its one-line title where
/// the sink may carry it, and a tap target opening the node it names when
/// this root declares a phone app. `devices` holds the phones' Apple push
/// tokens, and `apns` sends to them.
async fn push_board(
    apns: &hylla_notify::apns::ApnsSender,
    config: &hylla_config::NotifyConfig,
    devices: Option<&hylla_settings::SettingsDb>,
    link: Option<&hylla_settings::QuestionLink>,
    push: BoardPush<'_>,
) -> NotifyOutcome {
    let failed = |e: hylla_notify::NotifyError| NotifyOutcome {
        status: NotifyStatus::Failed,
        error: Some(e.to_string()),
    };
    let url = match link
        .map(|link| hylla_notify::question_url(link, push.opens.as_str()))
        .transpose()
    {
        Ok(url) => url,
        Err(e) => return failed(e),
    };
    let summary = match hylla_notify::QuestionSummary::new(push.title.into_owned(), url) {
        Ok(s) => s,
        Err(e) => return failed(e),
    };
    let sent = hylla_notify::notify_push_via(apns, config, devices, push.heading, &summary).await;
    if let Err(err) = &sent {
        tracing::warn!(error = %err, "board push failed; the write is still on the board");
    }
    match sent {
        Ok(hylla_notify::NotifyReceipt::Sent { .. }) => NotifyOutcome {
            status: NotifyStatus::Sent,
            error: None,
        },
        Ok(hylla_notify::NotifyReceipt::Disabled) => NotifyOutcome {
            status: NotifyStatus::Disabled,
            error: None,
        },
        Err(e) => failed(e),
    }
}

/// One comment, outcome, or answer.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WorkEntryDto {
    /// Node id.
    pub node_id: String,
    /// What it is: `comment`, `escalation`, `board_change`, `outcome` or
    /// `answer`. A `board_change` line is read in a card's history or by its
    /// id, never in a card's thread.
    pub kind: String,
    /// Its declared label, if it carries one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Whether it notifies whoever `to` names; absent on an entry written
    /// before entries said so.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notify: Option<bool>,
    /// The board change a `board_change` line records: `action` (moved,
    /// reordered, pinned, unpinned, archived, restored, edited, styled,
    /// reparented, recipients) and its details. A `reparented` line names the
    /// parent it left (`from`) and the one it went under (`to`), each a card
    /// node id and absent for none; a parent the caller cannot see is left
    /// out and `hidden` names which end it was. A `recipients` line names who
    /// the card's own recipients `added` and `removed`; one written while the
    /// card was the person's alone names no one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub change: Option<serde_json::Value>,
    /// Who wrote it.
    pub author: String,
    /// Free text.
    pub body: String,
    /// A comment sent as an escalation.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub escalated: bool,
    /// Who it is for, by name. Absent when it names no one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub to: Vec<String>,
    /// When it was sent, RFC 3339 in UTC. Absent on an outcome and on
    /// anything written before the time was kept.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<String>,
    /// Files attached to it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AttachmentDto>,
    /// What its text links to, by key.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<LinkDto>,
}

/// One question and its answers.
#[derive(Debug, Serialize, JsonSchema)]
pub struct QuestionDto {
    /// Node id.
    pub node_id: String,
    /// Who asked.
    pub author: String,
    /// One-line title, when the asker gave one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The question.
    pub body: String,
    /// Its declared label, if it carries one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Whether it notifies whoever it is for; absent on a question written
    /// before entries said so.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notify: Option<bool>,
    /// `true` while no answer exists.
    pub open: bool,
    /// Answers, in id order.
    pub answers: Vec<WorkEntryDto>,
    /// Nodes this question replies to or arose from (`caused_by`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub caused_by: Vec<String>,
    /// `true` for the question the card raised about itself; `false` for one
    /// asked on purpose. From the stored cause edge, never the title or the id.
    pub raised_by_card: bool,
    /// Questions raised in reply to this one, in id order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub follow_ups: Vec<String>,
    /// Corpus nodes it concerns.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub refs: Vec<CorpusRefWire>,
    /// Work nodes it concerns (`refers_to`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub work_refs: Vec<String>,
    /// Who it is for, by name. Absent when it names no one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub to: Vec<String>,
    /// When it was asked, RFC 3339 in UTC; absent when not kept.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<String>,
    /// Files attached to it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AttachmentDto>,
    /// What its text links to, by key.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<LinkDto>,
}

/// A card with everything hanging on it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CardDto {
    /// Card key.
    pub card_id: String,
    /// Card node id.
    pub node_id: String,
    /// Who created the card.
    pub author: String,
    /// Card text. A run's card holds its column here.
    pub body: String,
    /// Title of a card tied to no run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Column of a card tied to no run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<String>,
    /// Branch the card's work happens on, once linked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Key of the card this one belongs to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_card_id: Option<String>,
    /// Hidden from the default board read; nothing on it is deleted.
    pub archived: bool,
    /// Pinned: it sits above every card of its column that is not pinned.
    pub pinned: bool,
    /// Its declared kind, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Its colour, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub colour: Option<String>,
    /// Its place in its column's order, counted from 0. Given only when the read asks with
    /// `include_position: true`; never for an archived card or a run's card.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<usize>,
    /// Its index in its column's saved order, while that order keeps it. Any move with a
    /// `position`, by a person or an agent, puts the column in order: it saves the whole
    /// column's order as it then stands. Moving a listed card out saves the rest again. A
    /// card stays kept until its next activity. Absent for a card not kept, a pinned
    /// card, an archived card and a run's card.
    ///
    /// A column's order, top first: (1) pinned cards, newest `updated_seq` first; (2)
    /// cards without `saved_order_index`, newest `updated_seq` first; (3) cards with it,
    /// lowest first. Equal `updated_seq` goes by `node_id`, lower text first. So these
    /// fields alone order any two cards of one column that are not archived. One
    /// exception: a card a settings decision just moved, whose answer is not on the board
    /// yet, sits on top of its new column's unpinned cards (on top of all, when pinned);
    /// read with `include_position: true` to place it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saved_order_index: Option<usize>,
    /// The card version this read saw; a new one on every change to the card.
    pub version: String,
    /// The `work.db` write that created the card, counted from the first. It
    /// orders cards by age and is not a clock time.
    pub created_seq: i64,
    /// The `work.db` write that put the card on top: its creation, or the latest
    /// escalation on it. It is not the column's order: see `saved_order_index`.
    pub topped_seq: i64,
    /// The latest `work.db` write to the card or its thread: an edit, a move, a pin, an
    /// archive, a comment, a question, an answer or an outcome. Files attached later do
    /// not count. It orders the column's cards that are not kept: see `saved_order_index`.
    pub updated_seq: i64,
    /// How much hangs on the card, given even when the thread is left out.
    pub counts: ThreadCounts,
    /// Corpus nodes it concerns.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub refs: Vec<CorpusRefWire>,
    /// Work nodes it concerns (`refers_to`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub work_refs: Vec<String>,
    /// Who the card is for, by name. Absent when it names no one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub to: Vec<String>,
    /// Who besides its author may change its title and text, by name, as
    /// its author named them. Absent when it names no one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub editors: Vec<String>,
    /// When the card was made, RFC 3339 in UTC; absent when not kept.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<String>,
    /// Files attached to the card itself.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AttachmentDto>,
    /// What the card's text links to, by key.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<LinkDto>,
    /// Comments, in id order. Empty when the read left threads out.
    pub comments: Vec<WorkEntryDto>,
    /// Questions, in the order they were asked. Empty when the read left
    /// threads out.
    pub questions: Vec<QuestionDto>,
    /// Outcomes, in id order. Empty when the read left threads out.
    pub outcomes: Vec<WorkEntryDto>,
    /// `true` when this read left out the comments, questions and outcomes
    /// (`include_threads` not `true`), so empty lists there say nothing about
    /// the thread; `counts` still does.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub threads_omitted: bool,
    /// The card's duties, as `hylla_card_get` reads them: who answers for each,
    /// who holds it, its state and what it waits on. `[]` for a card with none.
    /// Absent on a board read, which reads no duties.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duties: Option<Vec<CardDutyDto>>,
    /// How many of the card's duty rows could not be read and are left out of
    /// `duties`. Absent when every one was read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duties_unreadable: Option<usize>,
}

/// One duty on a card, as `hylla_card_get` shows it. Its blockers and their
/// count are the ones the queue's row for the same duty shows.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CardDutyDto {
    /// Which duty, where one card holds several; absent for the card's one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duty: Option<String>,
    /// Who answers for it, by current name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// Who holds it and does the work, by current name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assignee: Option<String>,
    /// Its declared state, as stored.
    pub state: String,
    /// What must finish first, by node id: those you can see, finished or not.
    pub blocked_by: Vec<String>,
    /// How many others it waits on that you cannot see.
    pub blocked_out_of_sight: usize,
    /// That an agent it named as owner or assignee has ended, and who was
    /// told. Absent when none has.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub holder_ended: Option<HolderEndedDto>,
}

/// That an agent a duty named has ended, as stored on the duty.
#[derive(Debug, Serialize, JsonSchema)]
pub struct HolderEndedDto {
    /// The ended agent's board name, as current when the duty was marked.
    pub name: String,
    /// The token of that one ending, such as the agent's short id.
    pub ending: String,
    /// Who was told; empty when no notice could be written.
    pub told: Vec<String>,
    /// Whether nobody held the queue, so the work has no one to answer for it.
    pub orphaned: bool,
    /// When it was marked, RFC 3339.
    pub at: String,
}

impl From<hylla_work::HolderEnded> for HolderEndedDto {
    fn from(mark: hylla_work::HolderEnded) -> Self {
        Self {
            name: mark.name,
            ending: mark.ending,
            told: mark.told,
            orphaned: mark.orphaned,
            at: mark.at,
        }
    }
}

impl From<hylla_work::CardDuty> for CardDutyDto {
    fn from(duty: hylla_work::CardDuty) -> Self {
        Self {
            duty: duty.duty,
            owner: duty.owner,
            assignee: duty.assignee,
            state: duty.state,
            blocked_by: duty.blocked_by.iter().map(ToString::to_string).collect(),
            blocked_out_of_sight: duty.blocked_out_of_sight,
            holder_ended: duty.holder_ended.map(HolderEndedDto::from),
        }
    }
}

impl CardDto {
    /// Carries what the core read of the card's duties.
    ///
    /// A card-pinned agent whose own card sits in a private column reads no
    /// duty here: its sight does not see that column. A rare edge, card
    /// edge-a-card-pinned-agent-on-a-private-card-reads-no-duties-2026-11-17.
    fn carry_duties(&mut self, read: hylla_work::CardDuties) {
        self.duties = Some(read.duties.into_iter().map(CardDutyDto::from).collect());
        self.duties_unreadable = (read.unreadable > 0).then_some(read.unreadable);
    }

    /// Drops the thread's bodies and says so; `counts` keeps what hangs on it.
    fn omit_threads(&mut self) {
        self.comments.clear();
        self.questions.clear();
        self.outcomes.clear();
        self.threads_omitted = true;
    }
}

/// `hylla_board_entry_get` output: one thread entry and the card it is on.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoardEntryOutput {
    /// Key of the card the entry is on.
    pub card_id: String,
    /// That card's node id.
    pub card_node_id: String,
    /// The entry itself.
    pub entry: BoardEntryDto,
}

/// One thread entry, its related entries named by node id alone so a read
/// of one entry never carries another's text.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoardEntryDto {
    /// The entry: kind, author, body, when it was sent, and what it links.
    #[serde(flatten)]
    pub entry: WorkEntryDto,
    /// A question's one-line title, when the asker gave one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// A question's state: `true` while no answer exists. Absent on any
    /// other kind.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open: Option<bool>,
    /// An answer's question, by node id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub question_id: Option<String>,
    /// A question's answers, by node id.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub answer_ids: Vec<String>,
    /// Questions raised in reply to this question, by node id.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub follow_ups: Vec<String>,
    /// Nodes this entry replies to or arose from (`caused_by`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub caused_by: Vec<String>,
    /// Work nodes it concerns (`refers_to`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub work_refs: Vec<String>,
    /// Corpus nodes it concerns.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub refs: Vec<CorpusRefWire>,
}

/// One child card, by key and title alone: reading it is a separate call.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CardChildDto {
    /// Card key, as `card_id` in `hylla_card_get`.
    pub card_id: String,
    /// Card node id.
    pub node_id: String,
    /// Title of a card tied to no run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Column of a card tied to no run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<String>,
    /// Hidden from the default board read.
    pub archived: bool,
}

/// `hylla_card_children` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CardChildrenOutput {
    /// The parent card's key.
    pub card_id: String,
    /// This page's children, in the order they came under the card.
    pub children: Vec<CardChildDto>,
    /// Children this caller can read, across all pages.
    pub total: usize,
    /// `true` when `limit` cut children that follow.
    pub truncated: bool,
    /// Pass as `cursor` for the next page; absent on the last page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// How much hangs on one card.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ThreadCounts {
    /// Comments.
    pub comments: usize,
    /// Questions, answered or open.
    pub questions: usize,
    /// Questions with no answer yet.
    pub open_questions: usize,
    /// Outcomes.
    pub outcomes: usize,
}

/// What a board read left out, filter by filter. A card is counted once,
/// under the first of these that left it out, in this order. A read that names
/// `card_ids` reads no other card, so it cannot say what the whole board holds:
/// `on_board` and `archived` are absent, never a number that means something else.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct BoardFilterReport {
    /// Cards on the board an agent may read, archived ones included; the
    /// person's own columns are not counted. Absent under `card_ids`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on_board: Option<usize>,
    /// Left out because archived and `include_archived` was not set. Absent under
    /// `card_ids`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archived: Option<usize>,
    /// Left out by `columns`.
    pub not_in_columns: usize,
    /// Left out by `changed_since`.
    pub unchanged: usize,
    /// Matched every filter and were cut by `limit`.
    pub cut_by_limit: usize,
    /// `true` when every card's comments, questions and outcomes were left
    /// out (`include_threads` not `true`).
    pub threads_omitted: bool,
}

/// `hylla_board_get` output: every card that passed the filters, drained.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoardOutput {
    /// Cards, in id order.
    pub cards: Vec<CardDto>,
    /// `true` iff an explicit `limit` cut cards that passed the filters.
    pub truncated: bool,
    /// What the filters left out.
    pub filtered: BoardFilterReport,
}

/// `node` as an agent reads it; `original` is the file it is a marked copy
/// of, if it is one.
fn attachment_dto(node: &WorkNode, original: Option<&WorkNode>) -> Option<AttachmentDto> {
    let file = node.attachment.as_ref()?;
    Some(AttachmentDto {
        attachment_id: node.id.to_string(),
        file_name: file.file_name().to_owned(),
        path: file.path().to_owned(),
        size: file.size(),
        sha256: file.sha256().to_owned(),
        media_type: file.media_type().to_owned(),
        author: node.author.as_str().to_owned(),
        copy_of: original.and_then(|o| {
            Some(CopyOfDto {
                attachment_id: o.id.to_string(),
                file_name: o.attachment.as_ref()?.file_name().to_owned(),
            })
        }),
        pin: AttachmentPinDto::of(file),
    })
}

fn attachments_on(head: &WorkHead, id: &NodeId) -> Result<Vec<AttachmentDto>, WorkError> {
    let mut out = Vec::new();
    for node in head.attachments_of(id)? {
        let original = head.copy_of(&node.id)?;
        out.extend(attachment_dto(&node, original.as_ref()));
    }
    Ok(out)
}

/// What a thread entry is, as the wire names it.
fn entry_kind(node: &WorkNode) -> &'static str {
    match node.kind {
        WorkNodeKind::Comment if node.is_board_change() => "board_change",
        WorkNodeKind::Comment if node.escalated => "escalation",
        WorkNodeKind::Comment => "comment",
        WorkNodeKind::Outcome => "outcome",
        WorkNodeKind::Answer => "answer",
        WorkNodeKind::Question => "question",
        other => other.as_str(),
    }
}

/// Whether the caller may see a subject: the one access check, which no
/// agent passes for what is on a card in the person's own columns.
type Shows<'a> = &'a (dyn Fn(Subject<'_>) -> Result<bool, WorkError> + Sync);

/// The board change `node` records, as an agent reads it. A parent the
/// caller cannot see is left out, and `hidden` names which end it was, so no
/// private card's id reaches an agent. Who was picked or dropped while the
/// card was the person's alone was never sent, so a line in those words names
/// no one, here and on every route that reads a line through this. Where the card
/// went inside the person's columns stays theirs too: a move there holds no column
/// or place here, the line sending it or a decision settling it keeps only where it
/// went, and the line taking it in keeps its two ends and no place.
fn change_wire(node: &WorkNode, shows: Shows<'_>) -> Result<Option<serde_json::Value>, WorkError> {
    let Some(change) = &node.change else {
        return Ok(None);
    };
    let mut change = change.clone();
    if node.body == hylla_work::PRIVATE_RECIPIENTS_WORDS
        && let BoardChange::Recipients { added, removed } = &mut change
    {
        added.clear();
        removed.clear();
    }
    let mut hidden = Vec::new();
    if let BoardChange::Reparented { from, to } = &mut change {
        for (end, id) in [("from", from), ("to", to)] {
            let unseen = match id.as_ref() {
                Some(card) => !shows(Subject::Card(card))?,
                None => false,
            };
            if unseen {
                *id = None;
                hidden.push(end);
            }
        }
    }
    let mut value = serde_json::to_value(&change).map_err(|e| WorkError::Corrupt {
        id: node.id.clone(),
        reason: format!("board change: {e}"),
    })?;
    let private_place = node.private_place_fields();
    if let Some(object) = value.as_object_mut() {
        for field in private_place {
            object.remove(*field);
        }
    }
    hidden.extend_from_slice(private_place);
    if !hidden.is_empty()
        && let Some(object) = value.as_object_mut()
    {
        object.insert("hidden".to_owned(), serde_json::json!(hidden));
    }
    Ok(Some(value))
}

/// The [`Shows`] answer for a read pinned at `head`: the one access check,
/// each card's column as pending decisions leave it.
fn shows_in<'a>(
    head: &'a WorkHead,
    ahead: &'a DecisionsAhead,
    sight: &'a Sight,
) -> impl Fn(Subject<'_>) -> Result<bool, WorkError> + 'a {
    move |subject| sight.sees(head, Some(ahead), subject)
}

fn entry(
    head: &WorkHead,
    names: Option<&hylla_settings::BoardNames>,
    node: WorkNode,
    shows: Shows<'_>,
) -> Result<WorkEntryDto, WorkError> {
    let change = change_wire(&node, shows)?;
    // A parent the agent may not see is named only as a private card, and
    // every other by its title now. One with no row here is
    // gone, as the thread view reads every card a line names, and reads as
    // removed, which says nothing of it.
    let body = node.words(|id| {
        let sees = !head.ids_contains(id) || shows(Subject::Card(id))?;
        head.line_name(id, sees)
    })?;
    Ok(WorkEntryDto {
        attachments: attachments_on(head, &node.id)?,
        links: link_dtos(head, names, &node.links, shows)?,
        node_id: node.id.to_string(),
        kind: entry_kind(&node).to_owned(),
        label: node.label,
        notify: node.notify,
        change,
        author: node.author.as_str().to_owned(),
        escalated: node.escalated,
        to: node.to,
        sent_at: node.sent_at,
        body,
    })
}

/// Targets of `relation` edges leaving `from`, sorted so output order is stable.
fn targets_from(
    head: &WorkHead,
    from: &NodeId,
    relation: WorkEdgeKind,
) -> Result<Vec<String>, WorkError> {
    let mut to: Vec<String> = head
        .edges_from(from)?
        .into_iter()
        .filter(|e| e.kind == relation)
        .map(|e| e.to.to_string())
        .collect();
    to.sort();
    Ok(to)
}

/// The `work.db` write a snapshot belongs to. The work graph writes only
/// committed snapshots, one band per write, so the band counts writes; the
/// packed value would not fit a JavaScript number once the count grows.
fn write_number(at: Snapshot) -> i64 {
    at.value() / Snapshot::SCALE
}

fn check_card_key(tool: &'static str, field: &'static str, key: &str) -> Result<(), CardToolError> {
    let id = super::search::parse_node_id(key);
    if WorkNodeKind::of_id(&id) == Some(WorkNodeKind::Card) {
        let (_, card_key) = id.as_str().rsplit_once('/').expect("typed work card id");
        return Err(CardToolError::CardKeyIsNodeId {
            tool,
            field,
            node_id: id.to_string(),
            card_key: card_key.to_owned(),
        });
    }
    Ok(())
}

fn card_read_timing_delta(before: (u64, u64, u64), after: (u64, u64, u64)) -> (u64, u64, u64) {
    (after.0 - before.0, after.1 - before.1, after.2 - before.2)
}

/// The one key among `keys` that starts with `named`. The caller has already tried
/// `named` as a whole key. A blank name means no card.
///
/// # Errors
/// [`CardToolError::CardNotFound`] when no key starts with it;
/// [`CardToolError::CardKeyAmbiguous`] when several start with it.
fn resolve_key<'k>(
    tool: &'static str,
    keys: impl IntoIterator<Item = &'k str>,
    named: &str,
) -> Result<String, CardToolError> {
    check_named_key(tool, named)?;
    let not_found = || CardToolError::CardNotFound {
        tool,
        card_id: named.to_owned(),
    };
    let mut matches = Vec::new();
    for key in keys {
        if key.starts_with(named) {
            matches.push(key.to_owned());
        }
    }
    matches.sort();
    match matches.len() {
        0 => Err(not_found()),
        1 => Ok(matches.remove(0)),
        _ => Err(CardToolError::CardKeyAmbiguous {
            tool,
            prefix: named.to_owned(),
            matches,
        }),
    }
}

/// Refuses before any read what names no card: a node id, or a blank name.
fn check_named_key(tool: &'static str, named: &str) -> Result<(), CardToolError> {
    check_card_key(
        tool,
        if tool == "hylla_board_get" {
            "card_ids[]"
        } else if tool == "hylla_card_children" {
            "card_key"
        } else {
            "card_id"
        },
        named,
    )?;
    if named.trim().is_empty() {
        return Err(CardToolError::CardNotFound {
            tool,
            card_id: named.to_owned(),
        });
    }
    Ok(())
}

/// The one card `named` means among those `admitted`, at the pin: the card with that
/// key, else the only one whose key starts with it. It reads that card, or the cards
/// sharing that start, and no other, so it fails loud on what it read and costs what
/// that holds.
///
/// # Errors
/// As [`resolve_key`], and a row it read that is bad.
async fn named_card_facts(
    work: &WorkGraph,
    tool: &'static str,
    named: &str,
    at: Snapshot,
    admitted: impl Fn(&hylla_storage::WorkCardFacts) -> bool,
) -> Result<hylla_storage::WorkCardFacts, CardToolError> {
    let work_err = |source| CardToolError::work(tool, source);
    check_named_key(tool, named)?;
    let exact = work
        .card_facts_of_at(std::slice::from_ref(&work.card_id_named(named)), at)
        .await
        .map_err(work_err)?;
    if let Some(fact) = exact.into_iter().find(|fact| admitted(fact)) {
        return Ok(fact);
    }
    let mut starting = work
        .card_facts_starting_at(named, at)
        .await
        .map_err(work_err)?;
    starting.retain(|fact| admitted(fact));
    let key = resolve_key(tool, starting.iter().map(|fact| fact.key.as_str()), named)?;
    starting
        .into_iter()
        .find(|fact| fact.key == key)
        .ok_or_else(|| CardToolError::CardNotFound {
            tool,
            card_id: named.to_owned(),
        })
}

struct CardViewOptions<'a> {
    first_author: Option<&'a Author>,
    names: Option<&'a hylla_settings::BoardNames>,
    sight: &'a Sight,
    shows: Shows<'a>,
}

/// Card `id` with its whole thread, as it stands in `head`: every part of it
/// read at the one write `head` is pinned at, so a write landing meanwhile is
/// either all there or not there.
async fn card_view(
    head: &WorkHead,
    card_key: &str,
    id: &NodeId,
    created: Snapshot,
    place: CardPlace,
    options: CardViewOptions<'_>,
) -> Result<CardDto, WorkError> {
    let CardViewOptions {
        first_author,
        names,
        sight,
        shows,
    } = options;
    let mut comments = Vec::new();
    let mut questions = Vec::new();
    let mut outcomes = Vec::new();
    let card = head.node(id)?;
    let author = card.effective_maker(first_author.unwrap_or(&card.author));
    // Shared with every other board reader, so `changed_since` means what
    // the desktop's and the phone's "changed since" mean.
    let latest = head.thread_latest(id)?;
    // An escalation puts the card back on top.
    let mut topped = created;
    for id in head.sources_into(&card.id, WorkEdgeKind::On) {
        let read = head.version(&id)?;
        let node = read.node;
        match node.kind {
            // A board-change line is the card's history, read through
            // `hylla_card_history`, never part of the thread or its count.
            WorkNodeKind::Comment if node.is_board_change() => {}
            WorkNodeKind::Comment => {
                if node.escalated {
                    topped = topped.max(read.window.snapshot_start);
                }
                comments.push(entry(head, names, node, shows)?);
            }
            WorkNodeKind::Outcome => outcomes.push(entry(head, names, node, shows)?),
            WorkNodeKind::Question => {
                let mut answers = Vec::new();
                for answer in head.sources_into(&node.id, WorkEdgeKind::Answers) {
                    answers.push(entry(head, names, head.node(&answer)?, shows)?);
                }
                let mut follow_ups = Vec::new();
                for source in head.sources_into(&node.id, WorkEdgeKind::CausedBy) {
                    if head.node(&source)?.kind == WorkNodeKind::Question {
                        follow_ups.push(source.to_string());
                    }
                }
                // A question is written once, so the window it opened is when
                // it was asked; the id breaks ties within one band.
                let asked = read.window.snapshot_start;
                let (title, body) = head.card_question_words(sight, &node, &card.id).await?;
                questions.push((
                    asked,
                    QuestionDto {
                        follow_ups,
                        caused_by: targets_from(head, &node.id, WorkEdgeKind::CausedBy)?,
                        raised_by_card: head.raised_by_card(&node.id, &card.id)?,
                        work_refs: targets_from(head, &node.id, WorkEdgeKind::RefersTo)?,
                        refs: node.refs.iter().map(CorpusRefWire::of).collect(),
                        attachments: attachments_on(head, &node.id)?,
                        links: link_dtos(head, names, &node.links, shows)?,
                        node_id: node.id.to_string(),
                        author: node.author.as_str().to_owned(),
                        title,
                        body,
                        label: node.label,
                        notify: node.notify,
                        to: node.to,
                        sent_at: node.sent_at,
                        open: answers.is_empty(),
                        answers,
                    },
                ));
            }
            // The work graph admits `on` only from the three kinds above.
            other => {
                return Err(WorkError::Corrupt {
                    id: node.id,
                    reason: format!("{other:?} node carries an `on` edge"),
                });
            }
        }
    }
    questions.sort_by(|(a, qa), (b, qb)| a.cmp(b).then_with(|| qa.node_id.cmp(&qb.node_id)));
    let questions: Vec<QuestionDto> = questions.into_iter().map(|(_, q)| q).collect();
    // A parent in the person's own columns is not there to an agent, so the
    // card reads as under none. An open `child_of` edge over no row is damage,
    // and the read fails on that row rather than reading as under none.
    let parent_card_id = match head
        .edges_from(&card.id)?
        .into_iter()
        .find(|e| e.kind == WorkEdgeKind::ChildOf)
    {
        Some(parent) => {
            let key = head.key(&parent.to)?;
            shows(Subject::Card(&parent.to))?.then(|| key.to_owned())
        }
        None => None,
    };
    let counts = ThreadCounts {
        comments: comments.len(),
        questions: questions.len(),
        open_questions: questions.iter().filter(|q| q.open).count(),
        outcomes: outcomes.len(),
    };
    Ok(CardDto {
        parent_card_id,
        archived: card.archived,
        pinned: card.pinned,
        kind: card.card_kind,
        colour: card.colour,
        position: place.position.filter(|_| !card.archived),
        saved_order_index: place.saved_order_index.filter(|_| !card.archived),
        version: card.uuid.to_string(),
        created_seq: write_number(created),
        topped_seq: write_number(topped),
        updated_seq: write_number(latest),
        counts,
        work_refs: targets_from(head, &card.id, WorkEdgeKind::RefersTo)?,
        refs: card.refs.iter().map(CorpusRefWire::of).collect(),
        attachments: attachments_on(head, &card.id)?,
        links: link_dtos(head, names, &card.links, shows)?,
        card_id: card_key.to_owned(),
        node_id: card.id.to_string(),
        author: author.as_str().to_owned(),
        to: card.to,
        editors: card.editors,
        sent_at: card.sent_at,
        body: card.body,
        title: card.title,
        column: card.column,
        branch: card.branch,
        comments,
        questions,
        outcomes,
        threads_omitted: false,
        duties: None,
        duties_unreadable: None,
    })
}

impl HyllaServer {
    pub(crate) fn work_for(&self, tool: &'static str) -> Result<&WorkGraph, CardToolError> {
        self.work_graph()
            .ok_or(CardToolError::WorkNotConfigured { tool })
    }

    /// The pinned card, refusing any call that names another card or author.
    /// These tools are an agent's alone, so a serve with no pin is refused
    /// before [`reach`] is asked; the card is then [`reach`]'s answer, so a
    /// rule placed there binds them too.
    fn check_card_pin(
        &self,
        tool: &'static str,
        card_id: &str,
        agent_id: Option<&str>,
    ) -> Result<(), CardToolError> {
        let pin = self.card_pin().ok_or(CardToolError::NotPinned { tool })?;
        reach(tool, BoardCaller::Agent(pin), Some(card_id))?;
        pin.admit(tool, None, agent_id)
    }

    /// Who this serve speaks for. A spawn bound by an authority tuple and
    /// pinned to no card is neither an agent with a card nor the orchestrator,
    /// so it is refused rather than handed the orchestrator's reach.
    fn board_caller(&self, tool: &'static str) -> Result<BoardCaller<'_>, CardToolError> {
        match self.card_pin() {
            Some(pin) => Ok(BoardCaller::Agent(pin)),
            None if self.scope().authority.is_some() => Err(CardToolError::NotPinned { tool }),
            None => Ok(BoardCaller::Orchestrator),
        }
    }

    /// The key of the card this serve's caller reaches, given the card it
    /// named: [`reach`] asked of this serve, so a single tool and a batch item
    /// get one answer.
    fn reached<'a>(
        &'a self,
        tool: &'static str,
        named: Option<&'a str>,
    ) -> Result<&'a str, CardToolError> {
        reach(tool, self.board_caller(tool)?, named)
    }

    /// The card node for `card_id`, refusing an id that is not a card, and a
    /// card in a column whose cards are the person's alone, which no agent
    /// sees: to an agent it is not there.
    async fn existing_card(
        &self,
        work: &WorkGraph,
        tool: &'static str,
        card_id: &str,
    ) -> Result<WorkNode, CardToolError> {
        let not_found = || CardToolError::CardNotFound {
            tool,
            card_id: card_id.to_owned(),
        };
        let id = work
            .id_for(WorkNodeKind::Card, card_id)
            .map_err(|_| not_found())?;
        let node = match work.node(&id).await {
            Ok(node) if node.kind == WorkNodeKind::Card => node,
            Ok(_) | Err(WorkError::Storage(hylla_storage::StorageError::NodeNotFound { .. })) => {
                return Err(not_found());
            }
            Err(source) => return Err(CardToolError::work(tool, source)),
        };
        if !self.sight(tool).await?.sees_place(Place::Card {
            column: node.column.as_deref(),
        }) {
            return Err(not_found());
        }
        Ok(node)
    }

    /// What this serve's caller, an agent, sees: the one access check,
    /// over the columns whose cards are the person's alone,
    /// read now. A serve with no `settings.db` declares no columns, so it
    /// knows of none.
    pub(crate) async fn sight(&self, tool: &'static str) -> Result<Sight, CardToolError> {
        let Ok(db) = self.settings_db() else {
            return Ok(Sight::new(Reader::Agent, BTreeSet::new()));
        };
        Ok(Sight::of(
            Reader::Agent,
            &hylla_work::board_columns(db)
                .await
                .map_err(|source| CardToolError::settings(tool, READING_COLUMNS, source))?,
        ))
    }

    /// Which of `ids` this serve's caller may not see, by the one access check.
    /// A write naming no id reads nothing for it.
    async fn unseen_of(
        &self,
        work: &WorkGraph,
        tool: &'static str,
        ids: &[NodeId],
    ) -> Result<BTreeSet<NodeId>, CardToolError> {
        let mut unseen = BTreeSet::new();
        if ids.is_empty() {
            return Ok(unseen);
        }
        let work_err = |source| CardToolError::work(tool, source);
        let at = work.high_water().await.map_err(work_err)?;
        // Reading the decisions asks only the pin.
        let pin = work
            .recipient_items_head_at(Vec::new(), at)
            .await
            .map_err(work_err)?;
        let ahead = self.decisions_ahead(tool, work, &pin).await?;
        let sight = self.sight(tool).await?;
        for id in ids {
            if !sight
                .sees_stored(work, &ahead, id, at)
                .await
                .map_err(work_err)?
            {
                unseen.insert(id.clone());
            }
        }
        Ok(unseen)
    }

    /// Refuses `related` work refs as [`WorkGraph::check_related`] does, and one
    /// this serve's caller may not see as one that never existed, so a guess at a
    /// private id says nothing and no edge lands on a row the caller cannot read.
    async fn check_refs(
        &self,
        work: &WorkGraph,
        tool: &'static str,
        related: &[NodeId],
        pending: &[NodeId],
    ) -> Result<(), CardToolError> {
        let unseen = self.unseen_of(work, tool, related).await?;
        work.check_related_unseen(related, pending, &unseen)
            .await
            .map_err(|source| CardToolError::refused_or_work(tool, source))
    }

    /// The one card `named` means among those this serve's caller sees at the pin,
    /// by the column rule the whole-board read uses: a card it may not see neither
    /// matches a start nor crowds one.
    async fn seen_card_facts(
        &self,
        work: &WorkGraph,
        tool: &'static str,
        named: &str,
        at: Snapshot,
    ) -> Result<hylla_storage::WorkCardFacts, CardToolError> {
        // Reading the decisions asks only the pin.
        let pin = work
            .recipient_items_head_at(Vec::new(), at)
            .await
            .map_err(|source| CardToolError::work(tool, source))?;
        let ahead = self.decisions_ahead(tool, work, &pin).await?;
        let sight = self.sight(tool).await?;
        named_card_facts(work, tool, named, at, |fact| {
            sight.sees_place(Place::Card {
                column: ahead.column_of(
                    &fact.id,
                    fact.column.as_deref().or(fact.step_column.as_deref()),
                ),
            })
        })
        .await
    }

    /// One card with its thread. An agent reads the card it is pinned to, by
    /// its whole key; the orchestrator reads any card, by its key or the
    /// start of exactly one key, and the card is then [`reach`]'s answer.
    pub(crate) async fn run_card_get(
        &self,
        params: CardGetParams,
    ) -> Result<CardDto, CardToolError> {
        self.card_get_after_view(params, || async {}).await
    }

    /// `hylla_card_get` for `key` read the broad way, the whole head first, so
    /// a test can measure it beside the read a serve makes.
    #[cfg(test)]
    pub(crate) async fn card_get_broad_measurement(
        &self,
        key: &str,
    ) -> Result<CardDto, CardToolError> {
        const TOOL: &str = "hylla_card_get";
        let work_err = |source| CardToolError::work(TOOL, source);
        let work = self.work_for(TOOL)?;
        // The broad path reads the whole head first, so the key lookup is read from it too.
        let head = work.head().await.map_err(work_err)?;
        let keys = head
            .ids_of(WorkNodeKind::Card)
            .iter()
            .map(|id| head.key(id).map(str::to_owned))
            .collect::<Result<Vec<_>, _>>()
            .map_err(work_err)?;
        let key = resolve_key(TOOL, keys.iter().map(String::as_str), key)?;
        let card = self.existing_card(work, TOOL, &key).await?;
        let created = work
            .first_versions(WorkNodeKind::Card)
            .await
            .map_err(work_err)?;
        let first = created
            .get(&card.id)
            .ok_or_else(|| {
                work_err(WorkError::Corrupt {
                    id: card.id.clone(),
                    reason: "missing origin".into(),
                })
            })?
            .window
            .snapshot_start;
        let ahead = self.decisions_ahead(TOOL, work, &head).await?;
        let names = self.names_for_links(TOOL).await?;
        let sight = self.sight(TOOL).await?;
        // As `hylla_card_get` reads by default: no place is counted.
        let node = head.node(&card.id).map_err(work_err)?;
        let placed = Places::asked(None)
            .whole(&head, &created, &ahead)
            .and_then(|placed| placed.with_saved(&head, &own_columns([&node])))
            .map_err(work_err)?;
        let mut view = card_view(
            &head,
            &key,
            &card.id,
            first,
            placed.of_card(&head, &node, first).map_err(work_err)?,
            CardViewOptions {
                first_author: created.get(&card.id).map(|v| &v.node.author),
                names: names.as_ref(),
                sight: &sight,
                shows: &shows_in(&head, &ahead, &sight),
            },
        )
        .await
        .map_err(work_err)?;
        lay_decisions(&mut view, &card.id, &ahead, &placed);
        let no_names = hylla_settings::BoardNames::default();
        let duties = work
            .card_duties_at(
                &card.id,
                head.at(),
                &sight,
                names.as_ref().unwrap_or(&no_names),
            )
            .await
            .map_err(work_err)?;
        view.carry_duties(duties);
        Ok(view)
    }

    /// [`run_card_get`](Self::run_card_get), with `between` run once the
    /// card's view is taken and before anything is read from it: where a
    /// read from a second view would see a change the first did not.
    async fn card_get_after_view<F, Fut>(
        &self,
        params: CardGetParams,
        between: F,
    ) -> Result<CardDto, CardToolError>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        const TOOL: &str = "hylla_card_get";
        let work_err = |source| CardToolError::work(TOOL, source);
        let work = self.work_for(TOOL)?;
        let include_threads = params.includes_threads();
        #[cfg(test)]
        let measured = board_size_measure::enabled();
        #[cfg(test)]
        let started = std::time::Instant::now();
        #[cfg(test)]
        let before = work.reader_timing();
        let at = work.high_water().await.map_err(work_err)?;
        let (key, fact) = match self.board_caller(TOOL)? {
            BoardCaller::Agent(_) => {
                self.check_card_pin(TOOL, &params.card_id, None)?;
                let id = work.card_id_named(&params.card_id);
                let fact = work
                    .card_facts_of_at(std::slice::from_ref(&id), at)
                    .await
                    .map_err(work_err)?
                    .into_iter()
                    .next();
                (params.card_id, fact)
            }
            BoardCaller::Orchestrator => {
                let fact = self
                    .seen_card_facts(work, TOOL, &params.card_id, at)
                    .await?;
                let key = reach(TOOL, BoardCaller::Orchestrator, Some(&fact.key))?.to_owned();
                (key, Some(fact))
            }
        };
        let card = self.existing_card(work, TOOL, &key).await?;
        #[cfg(test)]
        let lookup_us = started.elapsed().as_micros();
        #[cfg(test)]
        let origin_started = std::time::Instant::now();
        // `existing_card` reads now and the facts read at the pin, so a card made
        // in between has no row at the pin. To this read it is not there yet.
        let Some(fact) = fact.filter(|fact| fact.id == card.id) else {
            return Err(CardToolError::CardNotFound {
                tool: TOOL,
                card_id: key,
            });
        };
        let first = fact.first_start;
        let origin = if fact.current_start != first {
            work.card_at(&fact.id, first).await.map_err(work_err)?
        } else {
            None
        };
        #[cfg(test)]
        let origin_us = origin_started.elapsed().as_micros();
        #[cfg(test)]
        let head_started = std::time::Instant::now();
        // The card and its thread are read at one write, so a change landing
        // meanwhile is all there or not there.
        let head = work
            .card_thread_head_at(&card.id, at)
            .await
            .map_err(work_err)?;
        #[cfg(test)]
        let head_us = head_started.elapsed().as_micros();
        #[cfg(test)]
        let projection_started = std::time::Instant::now();
        between().await;
        let card = head.node(&card.id).map_err(work_err)?;
        let ahead = self.decisions_ahead(TOOL, work, &head).await?;
        let placed = Places::asked(params.include_position)
            .around(work, std::slice::from_ref(&fact), &ahead, at)
            .await
            .map_err(work_err)?;
        let names = self.names_for_links(TOOL).await?;
        let sight = self.sight(TOOL).await?;
        let mut view = card_view(
            &head,
            &key,
            &card.id,
            first,
            placed.of_fact(&fact),
            CardViewOptions {
                first_author: origin.as_ref().map(|v| &v.node.author),
                names: names.as_ref(),
                sight: &sight,
                shows: &shows_in(&head, &ahead, &sight),
            },
        )
        .await
        .map_err(work_err)?;
        // Decisions land first, so `counts.open_questions` is true either way.
        lay_decisions(&mut view, &card.id, &ahead, &placed);
        if !include_threads {
            view.omit_threads();
        }
        let no_names = hylla_settings::BoardNames::default();
        let duties = work
            .card_duties_at(&card.id, at, &sight, names.as_ref().unwrap_or(&no_names))
            .await
            .map_err(work_err)?;
        view.carry_duties(duties);
        #[cfg(test)]
        if measured {
            let after = work.reader_timing();
            let timing = before.zip(after).map(|(a, b)| card_read_timing_delta(a, b));
            eprintln!(
                "CARD_MEASURE {}",
                serde_json::json!({
                    "lookup_us": lookup_us, "head_us": head_us, "origin_us": origin_us,
                    "projection_us": projection_started.elapsed().as_micros(),
                    "reader_gate_queue_operation_ns": timing,
                })
            );
        }
        Ok(view)
    }

    /// The parent card's key `named` means to this serve's caller at the pin: an agent
    /// names its own card whole; the orchestrator a whole key or the start of exactly
    /// one, which [`reach`] then answers. A row whose name makes another card's id names
    /// no card: reading on by that name would answer with the other card.
    async fn reached_card_key(
        &self,
        work: &WorkGraph,
        tool: &'static str,
        named: &str,
        at: Snapshot,
    ) -> Result<String, CardToolError> {
        match self.board_caller(tool)? {
            BoardCaller::Agent(pin) => {
                Ok(reach(tool, BoardCaller::Agent(pin), Some(named))?.to_owned())
            }
            BoardCaller::Orchestrator => {
                let fact = self.seen_card_facts(work, tool, named, at).await?;
                if fact.id != work.card_id_named(&fact.key) {
                    return Err(CardToolError::CardNotFound {
                        tool,
                        card_id: named.to_owned(),
                    });
                }
                Ok(reach(tool, BoardCaller::Orchestrator, Some(&fact.key))?.to_owned())
            }
        }
    }

    /// One thread entry by its node id, with the key of the card it is on.
    /// The card's read boundary is applied before anything about the entry
    /// is returned: an entry on a card the caller does not reach, or on one
    /// in the person's own columns, reads exactly as an id that names
    /// nothing, so neither its text nor its card's key leaks.
    pub(crate) async fn run_board_entry_get(
        &self,
        params: BoardEntryGetParams,
    ) -> Result<BoardEntryOutput, CardToolError> {
        const TOOL: &str = "hylla_board_entry_get";
        let work_err = |source| CardToolError::work(TOOL, source);
        let work = self.work_for(TOOL)?;
        let caller = self.board_caller(TOOL)?;
        let not_found = || CardToolError::EntryNotFound {
            tool: TOOL,
            entry_id: params.entry_id.clone(),
        };
        let id = super::search::parse_node_id(params.entry_id.clone());
        // A work id says its kind, so a card, file or receipt id is refused
        // before anything is read.
        if !WorkNodeKind::of_id(&id).is_some_and(WorkNodeKind::is_entry) {
            return Err(not_found());
        }
        // The entry, its card and its relations are read at one write.
        let at = work.high_water().await.map_err(work_err)?;
        // Reading the decisions asks only the pin.
        let pin = work
            .recipient_items_head_at(Vec::new(), at)
            .await
            .map_err(work_err)?;
        let ahead = self.decisions_ahead(TOOL, work, &pin).await?;
        // An answer `settings.db` decided that the board does not hold yet
        // reads as every board read shows it.
        let on_card = work.entry_card_at(&id, at).await.map_err(work_err)?;
        let decided = match on_card {
            Some(_) => None,
            None => Some(
                ahead
                    .by_question
                    .values()
                    .find(|d| d.answer_id == id)
                    .ok_or_else(not_found)?,
            ),
        };
        let card_id = match (on_card, decided) {
            (Some(card), _) => card,
            (None, Some(d)) => d.card.clone(),
            (None, None) => return Err(not_found()),
        };
        let Some(card) = work.card_at(&card_id, at).await.map_err(work_err)? else {
            if WorkNodeKind::of_id(&card_id) != Some(WorkNodeKind::Card) {
                return Err(not_found());
            }
            // A delete closes a card's edges with its row, so an edge still open
            // at this pin over no row is damage, and no entry that is absent.
            return Err(work_err(WorkError::Corrupt {
                id: card_id,
                reason: "an open edge names this card and no row holds it".to_owned(),
            }));
        };
        let key = card.key;
        // The boundary, before any row of the thread is read: a row that fails
        // to decode fails the read, which would tell a caller refused here that
        // the card has one. The card the caller reaches, and not one in the
        // person's columns as every board read places it.
        if !reaches_stored(TOOL, caller, &card_id, &key)? {
            return Err(not_found());
        }
        let sight = self.sight(TOOL).await?;
        if !sight.sees_place(Place::Card {
            column: ahead.column_of(&card_id, card.column.as_deref()),
        }) {
            return Err(not_found());
        }
        let head = work
            .card_thread_head_at(&card_id, at)
            .await
            .map_err(work_err)?;
        let stored = match head.node(&id) {
            Ok(node) if node.kind.is_entry() => Some(node),
            Ok(_) => return Err(not_found()),
            Err(WorkError::Storage(hylla_storage::StorageError::NodeNotFound { .. })) => None,
            Err(other) => return Err(work_err(other)),
        };
        if stored.is_none() && decided.is_none() {
            return Err(not_found());
        }
        let names = self.names_for_links(TOOL).await?;
        let entry = match (stored, decided) {
            (Some(node), _) => {
                let ids_into = |kind| -> Vec<String> {
                    head.sources_into(&node.id, kind)
                        .iter()
                        .map(ToString::to_string)
                        .collect()
                };
                let is_question = node.kind == WorkNodeKind::Question;
                let mut answer_ids = Vec::new();
                let mut follow_ups = Vec::new();
                if is_question {
                    answer_ids = ids_into(WorkEdgeKind::Answers);
                    if answer_ids.is_empty()
                        && let Some(d) = ahead.on_question(&node.id)
                    {
                        answer_ids.push(d.answer_id.to_string());
                    }
                    for source in head.sources_into(&node.id, WorkEdgeKind::CausedBy) {
                        if head.node(&source).map_err(work_err)?.kind == WorkNodeKind::Question {
                            follow_ups.push(source.to_string());
                        }
                    }
                }
                let question_id = match node.kind {
                    WorkNodeKind::Answer => head
                        .edges_from(&node.id)
                        .map_err(work_err)?
                        .into_iter()
                        .find(|e| e.kind == WorkEdgeKind::Answers)
                        .map(|e| e.to.to_string()),
                    _ => None,
                };
                let caused_by =
                    targets_from(&head, &node.id, WorkEdgeKind::CausedBy).map_err(work_err)?;
                let work_refs =
                    targets_from(&head, &node.id, WorkEdgeKind::RefersTo).map_err(work_err)?;
                let refs = node.refs.iter().map(CorpusRefWire::of).collect();
                let mut node = node;
                if is_question {
                    (node.title, node.body) = head
                        .card_question_words(&sight, &node, &card_id)
                        .await
                        .map_err(work_err)?;
                }
                let title = node.title.clone();
                BoardEntryDto {
                    entry: entry(
                        &head,
                        names.as_ref(),
                        node,
                        &shows_in(&head, &ahead, &sight),
                    )
                    .map_err(work_err)?,
                    title,
                    open: is_question.then_some(answer_ids.is_empty()),
                    question_id,
                    answer_ids,
                    follow_ups,
                    caused_by,
                    work_refs,
                    refs,
                }
            }
            (None, Some(d)) => BoardEntryDto {
                entry: WorkEntryDto {
                    node_id: d.answer_id.to_string(),
                    kind: "answer".to_owned(),
                    label: None,
                    notify: Some(true),
                    change: None,
                    author: hylla_work::DEVELOPER.to_owned(),
                    body: d.answer.clone(),
                    escalated: false,
                    to: d.to.clone(),
                    sent_at: Some(d.decision.decided_at.clone()),
                    attachments: Vec::new(),
                    links: Vec::new(),
                },
                title: None,
                open: None,
                question_id: Some(d.question.to_string()),
                answer_ids: Vec::new(),
                follow_ups: Vec::new(),
                caused_by: Vec::new(),
                work_refs: Vec::new(),
                refs: Vec::new(),
            },
            (None, None) => return Err(not_found()),
        };
        Ok(BoardEntryOutput {
            card_id: key,
            card_node_id: card_id.to_string(),
            entry,
        })
    }

    /// The child cards of one card, by key and title, in the order they came
    /// under it, paged
    /// on request. Only children the caller itself could read are listed or
    /// counted: a card in the person's own columns, or one an agent does not
    /// reach, is neither, as on every board read.
    pub(crate) async fn run_card_children(
        &self,
        params: CardChildrenParams,
    ) -> Result<CardChildrenOutput, CardToolError> {
        const TOOL: &str = "hylla_card_children";
        let work_err = |source| CardToolError::work(TOOL, source);
        let work = self.work_for(TOOL)?;
        if params.limit == Some(0) {
            return Err(CardToolError::ZeroLimit { tool: TOOL });
        }
        let caller = self.board_caller(TOOL)?;
        if let Some(cursor) = &params.cursor {
            check_card_key(TOOL, "cursor", cursor)?;
        }
        // One pin from the name to the last child, so a write landing during this call
        // is all there or not there. A parent with no row at the pin is no card with no
        // children.
        let at = work.high_water().await.map_err(work_err)?;
        let key = self
            .reached_card_key(work, TOOL, &params.card_key, at)
            .await?;
        let sight = self.sight(TOOL).await?;
        let not_found = || CardToolError::CardNotFound {
            tool: TOOL,
            card_id: key.clone(),
        };
        let parent_id = work
            .id_for(WorkNodeKind::Card, &key)
            .map_err(|_| not_found())?;
        let parent = work
            .card_at(&parent_id, at)
            .await
            .map_err(work_err)?
            .ok_or_else(not_found)?;
        if !sight.sees_place(Place::Card {
            column: parent.node.column.as_deref(),
        }) {
            return Err(not_found());
        }
        // Reading the decisions asks only the pin.
        let pin = work
            .recipient_items_head_at(Vec::new(), at)
            .await
            .map_err(work_err)?;
        let ahead = self.decisions_ahead(TOOL, work, &pin).await?;
        // A `child_of` edge opens when the child is made or put under this
        // card, so their order is the order the children came under it.
        let mut readable = Vec::new();
        for id in work
            .card_children_at(&parent_id, at)
            .await
            .map_err(work_err)?
        {
            if WorkNodeKind::of_id(&id) != Some(WorkNodeKind::Card) {
                continue;
            }
            // One write closes a child's row and its edge together, so an open
            // edge with no row is damage, never a delete: leaving the child out
            // would shrink the list and its total with no one told.
            let Some(found) = work.card_at(&id, at).await.map_err(work_err)? else {
                return Err(work_err(WorkError::Corrupt {
                    id,
                    reason: "an open child_of edge has no card row".to_owned(),
                }));
            };
            if !sight.sees_place(Place::Card {
                column: ahead.column_of(&id, found.column.as_deref()),
            }) {
                continue;
            }
            let child = found.node;
            let child_key = found.key;
            if !reaches_stored(TOOL, caller, &id, &child_key)? {
                continue;
            }
            let column = ahead
                .column_of(&id, child.column.as_deref())
                .map(str::to_owned);
            readable.push(CardChildDto {
                card_id: child_key,
                node_id: id.to_string(),
                title: child.title,
                column,
                archived: child.archived,
            });
        }
        let total = readable.len();
        let start = match &params.cursor {
            None => 0,
            Some(cursor) => {
                readable
                    .iter()
                    .position(|c| c.card_id == *cursor)
                    .ok_or_else(|| CardToolError::ChildCursorStale {
                        tool: TOOL,
                        cursor: cursor.clone(),
                    })?
                    + 1
            }
        };
        let mut children: Vec<CardChildDto> = readable.into_iter().skip(start).collect();
        let truncated = params
            .limit
            .is_some_and(|limit| children.len() > limit as usize);
        if let Some(limit) = params.limit {
            children.truncate(limit as usize);
        }
        let next_cursor = truncated
            .then(|| children.last().map(|c| c.card_id.clone()))
            .flatten();
        Ok(CardChildrenOutput {
            card_id: key,
            children,
            total,
            truncated,
            next_cursor,
        })
    }

    /// The board's names, which say who a person link names now; a serve with no `settings.db`
    /// knows none, and its person links read by id alone.
    async fn names_for_links(
        &self,
        tool: &'static str,
    ) -> Result<Option<hylla_settings::BoardNames>, CardToolError> {
        let Ok(db) = self.settings_db() else {
            return Ok(None);
        };
        db.board_names()
            .await
            .map(Some)
            .map_err(|source| CardToolError::settings(tool, READING_NAMES, source))
    }

    /// The decisions `settings.db` holds whose answers `head` lacks, which
    /// every board read shows in place of the ask. A serve with no
    /// `settings.db` holds none.
    async fn decisions_ahead(
        &self,
        tool: &'static str,
        work: &WorkGraph,
        head: &WorkHead,
    ) -> Result<DecisionsAhead, CardToolError> {
        let Ok(db) = self.settings_db() else {
            return Ok(DecisionsAhead::default());
        };
        DecisionsAhead::read(work, head, db)
            .await
            .map_err(|source| CardToolError::work(tool, source))
    }

    /// A comment or outcome on the card the caller reaches, never an
    /// escalation.
    pub(crate) async fn run_card_note(
        &self,
        tool: &'static str,
        kind: WorkNodeKind,
        mut params: CardNoteParams,
    ) -> Result<CardWriteOutput, CardToolError> {
        let send = NoteSend {
            links: std::mem::take(&mut params.links),
            ..NoteSend::default()
        };
        self.run_note(tool, kind, params, send).await
    }

    /// A comment on the card the caller reaches, sent as an escalation when it
    /// asks to be.
    pub(crate) async fn run_card_comment(
        &self,
        params: CardCommentParams,
    ) -> Result<CardWriteOutput, CardToolError> {
        let (note, send) = params.into_note();
        self.run_note("hylla_card_comment", WorkNodeKind::Comment, note, send)
            .await
    }

    /// Refuses a label the board does not declare, before anything is
    /// written, and answers the words the board shows for it. An escalation
    /// given no label is shown under the board's declared escalation label,
    /// in the person's words for it; a board that no longer declares that
    /// label refuses the escalation, naming the labels it has. A serve with
    /// no `settings.db` declares none.
    async fn check_label(
        &self,
        tool: &'static str,
        label: Option<&str>,
        escalate: bool,
    ) -> Result<Option<String>, CardToolError> {
        let label = match (label, escalate) {
            (Some(label), _) => label,
            (None, true) => hylla_settings::ESCALATION_ENTRY_LABEL,
            (None, false) => return Ok(None),
        };
        let db = self
            .settings_db()
            .map_err(|_| CardToolError::SettingsNotConfigured { tool })?;
        hylla_work::check_entry_label(db, Some(label))
            .await
            .map_err(|source| CardToolError::settings(tool, READING_ENTRY_LABELS, source))
    }

    /// A comment or outcome on the card the caller reaches. An agent writes as
    /// its pinned self; the orchestrator, which carries no pin, names the
    /// writer, and alone may send a comment as an escalation.
    async fn run_note(
        &self,
        tool: &'static str,
        kind: WorkNodeKind,
        params: CardNoteParams,
        send: NoteSend,
    ) -> Result<CardWriteOutput, CardToolError> {
        let NoteSend {
            escalate,
            notify,
            to,
            links,
        } = send;
        let work = self.work_for(tool)?;
        let caller = self.board_caller(tool)?;
        if let Some(card_id) = &params.card_id {
            check_card_key(tool, "card_id", card_id)?;
        }
        if let BoardCaller::Agent(pin) = caller {
            if escalate {
                return Err(CardToolError::EscalateOrchOnly {
                    tool,
                    pinned: pin.card_id().to_owned(),
                });
            }
            if !to.is_empty() {
                return Err(CardToolError::RecipientsOrchOnly {
                    tool,
                    pinned: pin.card_id().to_owned(),
                });
            }
            pin.admit(tool, params.card_id.as_deref(), params.agent_id.as_deref())?;
            pin.admit(tool, None, params.author.as_deref())?;
        }
        let card_key = reach(tool, caller, params.card_key.as_deref())?.to_owned();
        let author = match caller {
            BoardCaller::Agent(pin) => self.writer(tool, pin.agent_id()).await?,
            BoardCaller::Orchestrator => {
                for (arg, given) in [("card_id", &params.card_id), ("agent_id", &params.agent_id)] {
                    if given.is_some() {
                        return Err(CardToolError::PinArgWithoutPin { tool, arg });
                    }
                }
                let named = params
                    .author
                    .ok_or(CardToolError::AuthorNotNamed { tool })?;
                self.writer(tool, named).await?
            }
        };
        let card = self.existing_card(work, tool, &card_key).await?;
        let Reached { to, not_held } = self
            .addressed(tool, &author, to, Some(&card.id), SendTerms::default())
            .await?;
        if params.body.trim().is_empty() {
            return Err(CardToolError::refused_or_work(
                tool,
                WorkError::EmptyBody { field: "body" },
            ));
        }
        let label_words = self
            .check_label(tool, params.label.as_deref(), escalate)
            .await?;
        let mut note = NoteStep {
            tool,
            kind,
            card_name: card.title.unwrap_or_else(|| card_key.clone()),
            card_key,
            card: card.id,
            author,
            body: params.body,
            archived: card.archived,
            escalate,
            label: params.label,
            label_words,
            notify,
            to,
            not_held,
            links: WireLinks::default(),
        };
        note.check_escalation()?;
        // Last, so a refusal above never leaves a copy made for a link.
        if links.iter().any(is_mention) {
            check_wire_text(tool, None, &note.body, &links)?;
        }
        note.links = self.wire_links(tool, work, Some(&note.card), links).await?;
        self.write_note(work, note).await
    }

    /// A question on the pinned card as the pinned agent.
    pub(crate) async fn run_card_ask(
        &self,
        params: CardWriteParams,
    ) -> Result<CardWriteOutput, CardToolError> {
        let tool = "hylla_card_ask";
        let kind = WorkNodeKind::Question;
        let work = self.work_for(tool)?;
        self.check_card_pin(tool, &params.card_id, Some(&params.agent_id))?;
        let card = self.existing_card(work, tool, &params.card_id).await?;
        if params.body.trim().is_empty() {
            return Err(CardToolError::refused_or_work(
                tool,
                WorkError::EmptyBody { field: "body" },
            ));
        }
        let author = self.writer(tool, params.agent_id).await?;
        let mut note = NoteStep {
            tool,
            kind,
            card_name: card.title.unwrap_or_else(|| params.card_id.clone()),
            card_key: params.card_id,
            card: card.id,
            author,
            body: params.body,
            archived: card.archived,
            escalate: false,
            label: None,
            label_words: None,
            notify: None,
            to: Vec::new(),
            not_held: None,
            links: WireLinks::default(),
        };
        // Last, so a refusal above never leaves a copy made for a link.
        if params.links.iter().any(is_mention) {
            check_wire_text(tool, None, &note.body, &params.links)?;
        }
        note.links = self
            .wire_links(tool, work, Some(&note.card), params.links)
            .await?;
        self.write_note(work, note).await
    }

    pub(crate) async fn run_board_get(
        &self,
        params: BoardGetParams,
    ) -> Result<BoardOutput, CardToolError> {
        const TOOL: &str = "hylla_board_get";
        let work = self.work_for(TOOL)?;
        if let Some(pin) = self.card_pin() {
            return Err(CardToolError::OrchOnly {
                tool: TOOL,
                pinned: pin.card_id().to_owned(),
            });
        }
        if let Some(card_ids) = &params.card_ids {
            return self.board_get_named(work, card_ids, &params).await;
        }
        self.board_get_all(work, &params, Route::BySize).await
    }

    /// The card-scoped read alone, whatever the reply would hold: what the
    /// tests hold equal to the whole-graph read.
    #[cfg(test)]
    pub(crate) async fn run_board_get_scoped(
        &self,
        params: BoardGetParams,
    ) -> Result<BoardOutput, CardToolError> {
        let work = self.work_for("hylla_board_get")?;
        self.board_get_all(work, &params, Route::Scoped).await
    }

    /// [`run_board_get`](Self::run_board_get) for every card the caller sees, at
    /// one write: a card deleted, or a thread written, while this runs is either
    /// all there or not there. It reads where every card sits, to count and
    /// filter them; under `changed_since`, each kept card's latest write; the saved-order
    /// rows of the returned cards' columns, and under `include_position` every card of
    /// those columns, to place them; and the threads of the returned cards alone. No
    /// other card's thread is read, so a page costs its own cards, not the board.
    ///
    /// A reply that holds much of the board is read from the whole graph
    /// instead ([`Route::BySize`]): that read costs less for it.
    async fn board_get_all(
        &self,
        work: &WorkGraph,
        params: &BoardGetParams,
        route: Route,
    ) -> Result<BoardOutput, CardToolError> {
        const TOOL: &str = "hylla_board_get";
        let work_err = |source| CardToolError::work(TOOL, source);
        // No limit, or `changed_since`: the reply may hold the whole board, and
        // under `changed_since` the scoped read would read every shown card's
        // latest write, one statement a card. The session's "what is new" is
        // card speed-4-session-cursor-2026-11-12.
        if matches!(route, Route::BySize)
            && (params.limit.is_none() || params.changed_since.is_some())
        {
            return self.board_get_whole(work, params).await;
        }
        let at = work.high_water().await.map_err(work_err)?;
        // Reading the decisions asks only the pin.
        let pin = work
            .recipient_items_head_at(Vec::new(), at)
            .await
            .map_err(work_err)?;
        let ahead = self.decisions_ahead(TOOL, work, &pin).await?;
        let sight = self.sight(TOOL).await?;
        let places = work.board_card_places_at(at).await.map_err(work_err)?;
        // The person's own columns are not an agent's to see: their cards are
        // neither listed nor counted.
        let mut visible = Vec::with_capacity(places.len());
        for place in &places {
            let column = ahead
                .column_of(
                    &place.id,
                    place.column.as_deref().or(place.step_column.as_deref()),
                )
                .map(str::to_owned);
            if sight.sees_place(Place::Card {
                column: column.as_deref(),
            }) {
                visible.push((place, column));
            }
        }
        let mut filtered = BoardFilterReport {
            on_board: Some(visible.len()),
            threads_omitted: !params.includes_threads(),
            ..BoardFilterReport::default()
        };
        let mut archived = 0;
        let mut shown = Vec::with_capacity(visible.len());
        for (place, column) in visible {
            if place.archived && !params.include_archived {
                archived += 1;
            } else if let Some(columns) = &params.columns
                && !column
                    .as_ref()
                    .is_some_and(|column| columns.contains(column))
            {
                filtered.not_in_columns += 1;
            } else {
                shown.push(place.id.clone());
            }
        }
        filtered.archived = Some(archived);
        // The cap applies to what passed the filters, so a card left out never
        // spends it. Which cards the reply holds is settled before any thread is
        // read: a card's latest write is a fact of its row and its thread's edges.
        let limit = params.limit.map(|l| l as usize);
        if matches!(route, Route::BySize) {
            // A page of more than a quarter of the cards shown is cheaper from
            // the whole graph.
            let small = limit.is_some_and(|limit| {
                limit
                    .min(shown.len())
                    .saturating_mul(WHOLE_READ_CARDS_PER_SCOPED_CARD)
                    <= shown.len()
            });
            if !small {
                return self.board_get_whole(work, params).await;
            }
        }
        let returned = match params.changed_since {
            None => {
                let take = limit.unwrap_or(usize::MAX).min(shown.len());
                filtered.cut_by_limit = shown.len() - take;
                shown.truncate(take);
                self.facts_in_order(work, &shown, at).await?
            }
            Some(since) => {
                let mut returned = Vec::new();
                for fact in self.facts_in_order(work, &shown, at).await? {
                    // A decision ahead of the card's row changed what it reads,
                    // though its seq has not moved yet.
                    let decided = ahead.on_card(&fact.id).is_some();
                    if write_number(fact.thread_latest) <= since && !decided {
                        filtered.unchanged += 1;
                    } else if limit.is_some_and(|limit| returned.len() >= limit) {
                        filtered.cut_by_limit += 1;
                    } else {
                        returned.push(fact);
                    }
                }
                returned
            }
        };
        let mut cards = Vec::with_capacity(returned.len());
        if !returned.is_empty() {
            let places = Places::asked(params.include_position);
            let placed = match places.around(work, &returned, &ahead, at).await {
                Ok(placed) => placed,
                Err(error) => return Err(work_err(thread_fault_named(work, error, at).await)),
            };
            let ids: Vec<NodeId> = returned.iter().map(|fact| fact.id.clone()).collect();
            let revised: Vec<_> = returned
                .iter()
                .filter(|f| f.current_start != f.first_start)
                .map(|f| f.id.clone())
                .collect();
            let origins = work
                .first_card_authors_at(&revised, at)
                .await
                .map_err(work_err)?;
            let mut head = work
                .card_threads_batch_head_at(&ids, at)
                .await
                .map_err(work_err)?;
            head.prepare_card_question_words(&sight, &ids)
                .await
                .map_err(work_err)?;
            let names = self.names_for_links(TOOL).await?;
            let shows = shows_in(&head, &ahead, &sight);
            for fact in &returned {
                let mut view = card_view(
                    &head,
                    &fact.key,
                    &fact.id,
                    fact.first_start,
                    placed.of_fact(fact),
                    CardViewOptions {
                        first_author: origins.get(&fact.id),
                        names: names.as_ref(),
                        sight: &sight,
                        shows: &shows,
                    },
                )
                .await
                .map_err(work_err)?;
                lay_decisions(&mut view, &fact.id, &ahead, &placed);
                if filtered.threads_omitted {
                    view.omit_threads();
                }
                cards.push(view);
            }
        }
        Ok(BoardOutput {
            cards,
            truncated: filtered.cut_by_limit > 0,
            filtered,
        })
    }

    /// The facts of the cards `ids` names at the pin, in the order `ids` gives.
    /// Each was read where it sits at that pin, so one with no facts there is
    /// damage, not a card gone.
    async fn facts_in_order(
        &self,
        work: &WorkGraph,
        ids: &[NodeId],
        at: Snapshot,
    ) -> Result<Vec<hylla_storage::WorkCardFacts>, CardToolError> {
        const TOOL: &str = "hylla_board_get";
        let work_err = |source| CardToolError::work(TOOL, source);
        let read = match work.card_facts_of_at(ids, at).await {
            Ok(read) => read,
            Err(error) => return Err(work_err(thread_fault_named(work, error, at).await)),
        };
        let mut facts: HashMap<NodeId, hylla_storage::WorkCardFacts> = read
            .into_iter()
            .map(|fact| (fact.id.clone(), fact))
            .collect();
        ids.iter()
            .map(|id| {
                facts.remove(id).ok_or_else(|| {
                    work_err(WorkError::Corrupt {
                        id: id.clone(),
                        reason: "card placed at the pin has no facts there".to_owned(),
                    })
                })
            })
            .collect()
    }

    /// Refuses on a card-pinned serve. The dispatcher already closes the
    /// orch-only family; this holds when a handler is reached another way.
    pub(crate) fn refuse_pinned(&self, tool: &'static str) -> Result<(), CardToolError> {
        match self.card_pin() {
            Some(pin) => Err(CardToolError::OrchOnly {
                tool,
                pinned: pin.card_id().to_owned(),
            }),
            None => Ok(()),
        }
    }

    /// The board this serve controls: its work graph and its declarations.
    pub(crate) fn board_for(&self, tool: &'static str) -> Result<Board<'_>, CardToolError> {
        let work = self.work_for(tool)?;
        let db = self
            .settings_db()
            .map_err(|_| CardToolError::SettingsNotConfigured { tool })?;
        let board = Board::new(work, db);
        Ok(
            match self
                .board_channel
                .as_ref()
                .and_then(|channel| channel.live_claim())
            {
                Some(claim) => board.with_claim(claim),
                None => board,
            },
        )
    }

    fn limits_for(&self, tool: &'static str) -> Result<&WorkLimits, CardToolError> {
        self.work_limits()
            .ok_or(CardToolError::LimitsNotConfigured { tool })
    }

    /// The declared columns, and which of them need the developer.
    async fn board_columns(&self, tool: &'static str) -> Result<BoardColumns, CardToolError> {
        let db = self
            .settings_db()
            .map_err(|_| CardToolError::SettingsNotConfigured { tool })?;
        let read =
            hylla_work::board_columns(db)
                .await
                .map_err(|source| CardToolError::Settings {
                    tool,
                    what: READING_COLUMNS,
                    source: Box::new(source),
                })?;
        let declared = read
            .declared()
            .map_err(|source| CardToolError::work(tool, source))?;
        Ok(BoardColumns { read, declared })
    }

    /// The plan's columns, read from settings.db on first use.
    async fn plan_columns<'p>(
        &self,
        plan: &'p mut BoardPlan,
        tool: &'static str,
    ) -> Result<&'p BoardColumns, CardToolError> {
        let columns = match plan.columns.take() {
            Some(columns) => columns,
            None => self.board_columns(tool).await?,
        };
        Ok(plan.columns.insert(columns))
    }

    /// The card `key` names as the items before this one leave it.
    async fn plan_card(
        &self,
        work: &WorkGraph,
        plan: &mut BoardPlan,
        tool: &'static str,
        key: &str,
    ) -> Result<PlannedCard, CardToolError> {
        if let Some(card) = plan.cards.get(key) {
            return Ok(card.clone());
        }
        let node = self.existing_card(work, tool, key).await?;
        let card = PlannedCard {
            id: node.id,
            column: node.column,
            title: node.title,
            body: node.body,
            archived: node.archived,
        };
        plan.cards.insert(key.to_owned(), card.clone());
        Ok(card)
    }

    /// Checks one `create` against the board as the items before it leave it,
    /// running every check the write runs.
    #[allow(clippy::too_many_arguments)]
    async fn plan_create(
        &self,
        work: &WorkGraph,
        plan: &mut BoardPlan,
        author: &str,
        card_key: Option<String>,
        column: String,
        title: String,
        body: String,
        refs: Vec<CorpusRefWire>,
        work_refs: Vec<String>,
        parent_card_key: Option<String>,
        to: Vec<String>,
        ask: Option<bool>,
    ) -> Result<CreateStep, CardToolError> {
        const TOOL: &str = "hylla_card_create";
        let refuse = |source| CardToolError::refused_or_work(TOOL, source);
        if let Some(key) = &card_key {
            check_card_key(TOOL, "card_id", key)?;
        }
        if let Some(key) = &parent_card_key {
            check_card_key(TOOL, "parent_card_id", key)?;
        }
        // The new card joins its parent's thread, so naming a parent is a write
        // on the parent and must reach it.
        let parent_card_key = match parent_card_key {
            Some(key) => Some(self.reached(TOOL, Some(&key))?.to_owned()),
            None => None,
        };
        let author = self.writer(TOOL, author).await?;
        let Reached { to, not_held } = self
            .addressed(TOOL, &author, to, None, SendTerms::default())
            .await?;
        let refs = parse_refs(refs).map_err(refuse)?;
        let related = parse_work_refs(work_refs);
        let parent = parent_card_key
            .as_deref()
            .map(|key| work.id_for(WorkNodeKind::Card, key).map(|id| (key, id)))
            .transpose()
            .map_err(refuse)?;
        let columns = self.plan_columns(plan, TOOL).await?;
        let asks = ask.unwrap_or(true) && columns.needs_human(&column);
        let admitted = columns.declared.admit(&column);
        columns.admit_agent(TOOL, &column)?;
        let limits = self.limits_for(TOOL)?;
        // The limit governs keys a caller chooses; a minted key is ours.
        let key = match card_key {
            Some(chosen) => {
                limits.check_key(&chosen).map_err(refuse)?;
                chosen
            }
            None => uuid::Uuid::new_v4().to_string(),
        };
        limits.check_title(&title).map_err(refuse)?;
        limits.check_body("body", &body).map_err(refuse)?;
        admitted.map_err(refuse)?;
        hylla_work::check_corpus_refs(&refs).map_err(refuse)?;
        self.check_refs(work, TOOL, &related, &plan.created).await?;
        if let Some((parent_key, parent_id)) = &parent {
            let parent_card = match self.plan_card(work, plan, TOOL, parent_key).await {
                Ok(card) => card,
                Err(CardToolError::CardNotFound { .. }) => {
                    return Err(refuse(WorkError::UnknownParent {
                        id: parent_id.clone(),
                    }));
                }
                Err(other) => return Err(other),
            };
            if parent_card.column.is_none() {
                return Err(refuse(WorkError::NotABoardCard {
                    id: parent_id.clone(),
                }));
            }
        }
        let id = work.id_for(WorkNodeKind::Card, &key).map_err(refuse)?;
        let taken = plan.cards.contains_key(&key)
            || match work.node(&id).await {
                Ok(_) => true,
                Err(WorkError::Storage(hylla_storage::StorageError::NodeNotFound { .. })) => false,
                Err(source) => return Err(CardToolError::work(TOOL, source)),
            };
        if taken {
            return Err(refuse(WorkError::AlreadyExists { id }));
        }
        if asks {
            self.notify_for(TOOL)?;
        }
        plan.cards.insert(
            key.clone(),
            PlannedCard {
                id: id.clone(),
                column: Some(column.clone()),
                title: Some(title.clone()),
                body: body.clone(),
                archived: false,
            },
        );
        plan.created.push(id);
        Ok(CreateStep {
            new: NewCard {
                key,
                author,
                title,
                column,
                body,
                to,
            },
            refs,
            related,
            parent: parent.map(|(_, id)| id),
            asks,
            not_held,
            files: ProbedFiles::default(),
            links: WireLinks::default(),
        })
    }

    /// Checks one `move`; a card entering a column that needs the developer
    /// must also be askable as a question.
    #[allow(clippy::too_many_arguments)]
    async fn plan_move(
        &self,
        work: &WorkGraph,
        plan: &mut BoardPlan,
        author: &str,
        card_key: String,
        column: String,
        position: Option<u32>,
        ask: Option<bool>,
    ) -> Result<MoveStep, CardToolError> {
        const TOOL: &str = "hylla_card_move";
        let refuse = |source| CardToolError::refused_or_work(TOOL, source);
        let card_key = self.reached(TOOL, Some(&card_key))?.to_owned();
        let author = self.writer(TOOL, author).await?;
        let card = self.plan_card(work, plan, TOOL, &card_key).await?;
        let columns = self.plan_columns(plan, TOOL).await?;
        let asks = ask.unwrap_or(true) && columns.needs_human(&column);
        let admitted = columns.declared.admit(&column);
        if card.column.is_none() {
            return Err(refuse(WorkError::NotABoardCard { id: card.id }));
        }
        admitted.map_err(refuse)?;
        columns.admit_agent(TOOL, &column)?;
        let enters = asks && card.column.as_deref() != Some(column.as_str());
        if enters {
            let limits = self.limits_for(TOOL)?;
            check_card_question(limits, card.title.as_deref(), &card.body).map_err(refuse)?;
            self.notify_for(TOOL)?;
        }
        if let Some(planned) = plan.cards.get_mut(&card_key) {
            planned.column = Some(column.clone());
        }
        Ok(MoveStep {
            card_key,
            author,
            column,
            position: position.map(|p| p as usize),
            asks,
        })
    }

    /// Checks one `archive` or `unarchive`.
    async fn plan_archive(
        &self,
        work: &WorkGraph,
        plan: &mut BoardPlan,
        tool: &'static str,
        archived: bool,
        params: CardArchiveParams,
    ) -> Result<ArchiveStep, CardToolError> {
        let CardArchiveParams {
            card_key,
            author,
            archive_reach,
        } = params;
        let refuse = |source| CardToolError::refused_or_work(tool, source);
        let card_key = self.reached(tool, Some(&card_key))?.to_owned();
        let mut author = self.writer(tool, &author).await?;
        let card = self.plan_card(work, plan, tool, &card_key).await?;
        if archive_reach == Some(ArchiveReach::Own) {
            let Some(channel) = &self.board_channel else {
                return Err(CardToolError::ArchiveNotOwned {
                    tool,
                    author: author.as_str().to_owned(),
                    card_key,
                });
            };
            let mut bound = channel.author().clone();
            if bound.id().is_none()
                && let Some(names) = self.names_for_links(tool).await?
                && let Some(id) = names.id_of(bound.as_str())
            {
                bound = bound.with_id(id);
            }
            let creator = work.maker(&card.id).await.map_err(refuse)?;
            let owns = match (bound.id(), creator.id()) {
                (Some(bound_id), Some(creator_id)) => bound_id == creator_id,
                _ => bound.as_str() == creator.as_str(),
            };
            if !owns || author.as_str() != bound.as_str() {
                return Err(CardToolError::ArchiveNotOwned {
                    tool,
                    author: bound.as_str().to_owned(),
                    card_key,
                });
            }
            author = bound.clone();
        }
        if card.column.is_none() {
            return Err(refuse(WorkError::NotABoardCard { id: card.id }));
        }
        if let Some(planned) = plan.cards.get_mut(&card_key) {
            planned.archived = archived;
        }
        Ok(ArchiveStep {
            reach: archive_reach,
            tool,
            card_key,
            author,
            archived,
        })
    }

    /// Checks one question to the developer.
    #[allow(clippy::too_many_arguments)]
    async fn plan_ask(
        &self,
        work: &WorkGraph,
        plan: &mut BoardPlan,
        author: &str,
        card_key: String,
        title: String,
        body: String,
        refs: Vec<CorpusRefWire>,
        work_refs: Vec<String>,
        to: Vec<String>,
    ) -> Result<AskStep, CardToolError> {
        const TOOL: &str = "hylla_question_ask";
        let refuse = |source| CardToolError::refused_or_work(TOOL, source);
        let card_key = self.reached(TOOL, Some(&card_key))?.to_owned();
        let author = self.writer(TOOL, author).await?;
        let refs = parse_refs(refs).map_err(refuse)?;
        let related = parse_work_refs(work_refs);
        let card = self.plan_card(work, plan, TOOL, &card_key).await?;
        let Reached { to, not_held } = self
            .addressed(TOOL, &author, to, Some(&card.id), SendTerms::default())
            .await?;
        let limits = self.limits_for(TOOL)?;
        if tells_developer(&to) {
            self.notify_for(TOOL)?;
        }
        if card.column.is_none() {
            return Err(refuse(WorkError::NotABoardCard { id: card.id }));
        }
        limits.check_title(&title).map_err(refuse)?;
        limits.check_body("body", &body).map_err(refuse)?;
        hylla_work::check_corpus_refs(&refs).map_err(refuse)?;
        self.check_refs(work, TOOL, &related, &plan.created).await?;
        Ok(AskStep {
            card_key,
            question: NewQuestion {
                key: uuid::Uuid::new_v4().to_string(),
                author,
                title,
                body,
                refs,
                to,
                terminal: self.terminal_identity().map(str::to_owned),
            },
            related,
            not_held,
            files: ProbedFiles::default(),
            links: WireLinks::default(),
        })
    }

    /// Checks one comment or outcome on a card the caller names.
    #[allow(clippy::too_many_arguments)]
    async fn plan_note(
        &self,
        work: &WorkGraph,
        plan: &mut BoardPlan,
        tool: &'static str,
        kind: WorkNodeKind,
        author: &str,
        card_key: String,
        body: String,
        escalate: bool,
        label: Option<String>,
        notify: Option<bool>,
        to: Vec<String>,
    ) -> Result<NoteStep, CardToolError> {
        let card_key = self.reached(tool, Some(&card_key))?.to_owned();
        let author = self.writer(tool, author).await?;
        let card = self.plan_card(work, plan, tool, &card_key).await?;
        let Reached { to, not_held } = self
            .addressed(tool, &author, to, Some(&card.id), SendTerms::default())
            .await?;
        if body.trim().is_empty() {
            return Err(CardToolError::refused_or_work(
                tool,
                WorkError::EmptyBody { field: "body" },
            ));
        }
        let label_words = self.check_label(tool, label.as_deref(), escalate).await?;
        let note = NoteStep {
            tool,
            kind,
            card_name: card.title.unwrap_or_else(|| card_key.clone()),
            card_key,
            card: card.id,
            author,
            body,
            archived: card.archived,
            escalate,
            label,
            label_words,
            notify,
            to,
            not_held,
            links: WireLinks::default(),
        };
        note.check_escalation()?;
        if note.notifies() {
            self.notify_for(tool)?;
        }
        Ok(note)
    }

    /// Checks one attach, probing every file before anything is written.
    async fn plan_attach(
        &self,
        work: &WorkGraph,
        plan: &mut BoardPlan,
        author: &str,
        card_key: String,
        target_id: Option<String>,
        paths: Vec<String>,
    ) -> Result<AttachStep, CardToolError> {
        const TOOL: &str = "hylla_card_attach";
        let refuse = |source| CardToolError::refused_or_work(TOOL, source);
        let card_key = self.reached(TOOL, Some(&card_key))?.to_owned();
        let author = self.writer(TOOL, author).await?;
        let card = self.plan_card(work, plan, TOOL, &card_key).await?;
        let target = match target_id {
            None => card.id,
            Some(raw) => {
                let not_on_card = || CardToolError::TargetNotOnCard {
                    tool: TOOL,
                    target_id: raw.clone(),
                    card_id: card_key.clone(),
                };
                let id = super::search::parse_node_id(raw.clone());
                let node = match work.node(&id).await {
                    Ok(node) => node,
                    Err(WorkError::Storage(hylla_storage::StorageError::NodeNotFound {
                        ..
                    })) => return Err(not_on_card()),
                    Err(source) => return Err(CardToolError::work(TOOL, source)),
                };
                if !work
                    .hangs_on(&node, &card.id)
                    .await
                    .map_err(|source| CardToolError::work(TOOL, source))?
                {
                    return Err(not_on_card());
                }
                node.id
            }
        };
        if paths.is_empty() {
            return Err(refuse(WorkError::EmptyBody { field: "paths" }));
        }
        let files = self.probe_files(TOOL, paths).await?;
        Ok(AttachStep {
            card_key,
            target,
            author,
            files,
        })
    }

    /// Checks one batch item as its single tool would.
    async fn plan_item(
        &self,
        work: &WorkGraph,
        plan: &mut BoardPlan,
        author: &str,
        item: BoardBatchItem,
    ) -> Result<BoardStep, CardToolError> {
        match &item {
            BoardBatchItem::Create {
                card_key,
                parent_card_key,
                ..
            } => {
                if let Some(key) = card_key {
                    check_card_key(item.tool(), "card_key", key)?;
                }
                if let Some(key) = parent_card_key {
                    check_card_key(item.tool(), "parent_card_key", key)?;
                }
            }
            BoardBatchItem::Move { card_key, .. }
            | BoardBatchItem::Archive { card_key }
            | BoardBatchItem::Unarchive { card_key }
            | BoardBatchItem::Ask { card_key, .. }
            | BoardBatchItem::Comment { card_key, .. }
            | BoardBatchItem::Outcome { card_key, .. }
            | BoardBatchItem::Attach { card_key, .. }
            | BoardBatchItem::Edit { card_key, .. }
            | BoardBatchItem::Ack { card_key, .. } => {
                check_card_key(item.tool(), "card_key", card_key)?
            }
        }
        match item {
            BoardBatchItem::Create {
                card_key,
                column,
                title,
                body,
                refs,
                work_refs,
                parent_card_key,
                to,
                links,
                ask,
            } => {
                let prior_creates = plan.created.len();
                let mut step = self
                    .plan_create(
                        work,
                        plan,
                        author,
                        card_key,
                        column,
                        title,
                        body,
                        refs,
                        work_refs,
                        parent_card_key,
                        to,
                        ask,
                    )
                    .await?;
                // Last, so a refusal above never leaves a copy made for a link.
                step.links = self
                    .wire_links_in_plan(
                        "hylla_card_create",
                        work,
                        None,
                        links,
                        Some((plan, prior_creates)),
                    )
                    .await?;
                Ok(BoardStep::Create(step))
            }
            BoardBatchItem::Move {
                card_key,
                column,
                position,
                ask,
            } => self
                .plan_move(work, plan, author, card_key, column, position, ask)
                .await
                .map(BoardStep::Move),
            BoardBatchItem::Archive { card_key } => self
                .plan_archive(
                    work,
                    plan,
                    "hylla_card_archive",
                    true,
                    CardArchiveParams {
                        author: author.to_owned(),
                        card_key,
                        archive_reach: None,
                    },
                )
                .await
                .map(BoardStep::Archive),
            BoardBatchItem::Unarchive { card_key } => self
                .plan_archive(
                    work,
                    plan,
                    "hylla_card_unarchive",
                    false,
                    CardArchiveParams {
                        author: author.to_owned(),
                        card_key,
                        archive_reach: None,
                    },
                )
                .await
                .map(BoardStep::Archive),
            BoardBatchItem::Ask {
                card_key,
                title,
                body,
                refs,
                work_refs,
                to,
                links,
            } => {
                let mut step = self
                    .plan_ask(
                        work, plan, author, card_key, title, body, refs, work_refs, to,
                    )
                    .await?;
                let card = plan.cards.get(&step.card_key).map(|c| c.id.clone());
                step.links = self
                    .wire_links_in_plan(
                        "hylla_question_ask",
                        work,
                        planned_link_card(plan, card.as_ref()),
                        links,
                        Some((plan, plan.created.len())),
                    )
                    .await?;
                Ok(BoardStep::Ask(step))
            }
            BoardBatchItem::Comment {
                card_key,
                body,
                escalate,
                label,
                notify,
                to,
                links,
            } => {
                let note = self
                    .plan_note(
                        work,
                        plan,
                        "hylla_card_comment",
                        WorkNodeKind::Comment,
                        author,
                        card_key,
                        body,
                        escalate,
                        label,
                        notify,
                        to,
                    )
                    .await?;
                self.plan_note_links(work, plan, note, links)
                    .await
                    .map(BoardStep::Note)
            }
            BoardBatchItem::Outcome {
                card_key,
                body,
                label,
                links,
            } => {
                let note = self
                    .plan_note(
                        work,
                        plan,
                        "hylla_card_outcome",
                        WorkNodeKind::Outcome,
                        author,
                        card_key,
                        body,
                        false,
                        label,
                        None,
                        Vec::new(),
                    )
                    .await?;
                self.plan_note_links(work, plan, note, links)
                    .await
                    .map(BoardStep::Note)
            }
            BoardBatchItem::Attach {
                card_key,
                target_id,
                paths,
            } => self
                .plan_attach(work, plan, author, card_key, target_id, paths)
                .await
                .map(BoardStep::Attach),
            BoardBatchItem::Edit {
                card_key,
                version,
                title,
                patch,
                links_add,
                links_remove,
            } => {
                let step = self
                    .plan_patch(
                        work,
                        "hylla_card_patch",
                        author,
                        PatchRequest {
                            card_key,
                            version,
                            title,
                            ops: patch,
                            links_add,
                            links_remove,
                        },
                        Some((plan, plan.created.len())),
                    )
                    .await?;
                // Later items see the card as this edit leaves it, and a second edit of it is
                // refused, since this one re-versions it.
                plan.cards.insert(
                    step.card_key.clone(),
                    PlannedCard {
                        id: step.card.id.clone(),
                        column: step.card.column.clone(),
                        title: step.title.clone().or_else(|| step.card.title.clone()),
                        body: step.body.clone().unwrap_or_else(|| step.card.body.clone()),
                        archived: step.card.archived,
                    },
                );
                Ok(BoardStep::Edit(Box::new(step)))
            }
            BoardBatchItem::Ack { card_key, item_id } => self
                .validate_ack_item("hylla_card_ack", CardAckParams { card_key, item_id })
                .await
                .map(|(card_key, item)| {
                    BoardStep::Ack(AckStep {
                        card_key,
                        item: item.id,
                    })
                }),
        }
    }

    /// `note` with its links resolved, last, so a refusal in its checks never left a copy.
    async fn plan_note_links(
        &self,
        work: &WorkGraph,
        plan: &BoardPlan,
        mut note: NoteStep,
        links: Vec<LinkWire>,
    ) -> Result<NoteStep, CardToolError> {
        note.links = self
            .wire_links_in_plan(
                note.tool,
                work,
                planned_link_card(plan, Some(&note.card)),
                links,
                Some((plan, plan.created.len())),
            )
            .await?;
        Ok(note)
    }

    /// Writes one checked step. A card entering a column that needs the
    /// developer raises its question and pushes it after the card lands.
    async fn apply_step(
        &self,
        work: &WorkGraph,
        plan: &mut BoardPlan,
        step: BoardStep,
    ) -> Result<BatchItemResult, CardToolError> {
        match step {
            BoardStep::Create(step) => self
                .apply_create(work, plan, step)
                .await
                .map(BatchItemResult::Written),
            BoardStep::Move(step) => self
                .apply_move(work, plan, step)
                .await
                .map(BatchItemResult::Moved),
            BoardStep::Archive(step) => self
                .apply_archive(work, step)
                .await
                .map(BatchItemResult::State),
            BoardStep::Ask(step) => self
                .apply_ask(work, step)
                .await
                .map(BatchItemResult::Written),
            BoardStep::Note(note) => self
                .write_note(work, note)
                .await
                .map(BatchItemResult::Written),
            BoardStep::Attach(step) => Self::apply_attach(work, step)
                .await
                .map(BatchItemResult::Attached),
            BoardStep::Edit(step) => self.apply_patch(*step).await.map(BatchItemResult::State),
            BoardStep::Ack(step) => self
                .write_ack(work, step.card_key, &step.item)
                .await
                .map(BatchItemResult::Acked),
        }
    }

    async fn apply_attach(
        work: &WorkGraph,
        step: AttachStep,
    ) -> Result<CardAttachOutput, CardToolError> {
        const TOOL: &str = "hylla_card_attach";
        let landed = land_files(work, TOOL, step.files).await?;
        let attachments =
            attach_files(work, TOOL, &step.target, &step.author, landed.files).await?;
        Ok(CardAttachOutput {
            card_id: step.card_key,
            target_id: step.target.to_string(),
            attachments,
        })
    }

    async fn apply_create(
        &self,
        work: &WorkGraph,
        plan: &mut BoardPlan,
        step: CreateStep,
    ) -> Result<CardWriteOutput, CardToolError> {
        const TOOL: &str = "hylla_card_create";
        let refuse = |source| CardToolError::refused_or_work(TOOL, source);
        let copies = step.links.copies;
        // A refusal before the card lands leaves no copy made for one of its links.
        let unlinked = |e: CardToolError| {
            remove_link_copies(&copies);
            e
        };
        let limits = self.limits_for(TOOL).map_err(unlinked)?;
        // Resolved before the card lands, so a missing sink refuses the write
        // rather than stranding a card that asks nobody.
        let notify = if step.asks {
            Some(self.notify_for(TOOL).map_err(unlinked)?)
        } else {
            None
        };
        let key = step.new.key.clone();
        let author = step.new.author.clone();
        let column = step.new.column.clone();
        let columns = self.plan_columns(plan, TOOL).await.map_err(unlinked)?;
        let not_held = step.not_held;
        // Copied in before the card is written, so a copy that fails writes
        // no card.
        let landed = land_files(work, TOOL, step.files).await.map_err(unlinked)?;
        let card = match work
            .create_card_linking(
                step.new,
                &columns.declared,
                limits,
                step.refs,
                &step.related,
                step.parent.as_ref(),
                step.links.links,
            )
            .await
        {
            Ok((card, _)) => card,
            Err(source) => {
                landed.discard();
                return Err(unlinked(refuse(source)));
            }
        };
        // Attached before any question is raised, so the card a tap opens
        // already shows them.
        attach_files(work, TOOL, &card.id, &author, landed.files).await?;
        let needs_you = match notify {
            Some(notify) => Some(
                self.raise_needs_you(TOOL, work, limits, notify, &key, &column, &card, author)
                    .await?,
            ),
            None => None,
        };
        Ok(CardWriteOutput {
            node_id: card.id.to_string(),
            key: key.clone(),
            kind: WorkNodeKind::Card.as_str().to_owned(),
            card_id: key,
            author: card.author.as_str().to_owned(),
            notify: None,
            needs_you,
            not_held,
        })
    }

    async fn apply_move(
        &self,
        work: &WorkGraph,
        plan: &mut BoardPlan,
        step: MoveStep,
    ) -> Result<CardMoveOutput, CardToolError> {
        const TOOL: &str = "hylla_card_move";
        let refuse = |source| CardToolError::refused_or_work(TOOL, source);
        let card = self.existing_card(work, TOOL, &step.card_key).await?;
        // Decided on the card as read now: a card already in the column has
        // not entered it, so it asks nothing again.
        let enters = step.asks && card.column.as_deref() != Some(step.column.as_str());
        // Everything the question needs is checked on the card as read now,
        // before it moves, so a question that could not be asked refuses the
        // move rather than leaving the card in the column asking nobody.
        let asking = if enters {
            let limits = self.limits_for(TOOL)?;
            check_card_question(limits, card.title.as_deref(), &card.body).map_err(refuse)?;
            Some((limits, self.notify_for(TOOL)?))
        } else {
            None
        };
        self.plan_columns(plan, TOOL).await?;
        let speaks_for = self.move_speaks_for(TOOL).await;
        let moved = self
            .board_for(TOOL)?
            .place_outcome_speaking(
                &card,
                &step.author,
                speaks_for.as_ref(),
                &step.column,
                step.position,
            )
            .await
            .map_err(|source| CardToolError::board(TOOL, source))?;
        let needs_you = match asking {
            Some((limits, notify)) => Some(
                self.raise_needs_you(
                    TOOL,
                    work,
                    limits,
                    notify,
                    &step.card_key,
                    &step.column,
                    &moved.card,
                    step.author,
                )
                .await?,
            ),
            None => None,
        };
        let finished = (!moved.finished.is_empty())
            .then(|| moved.finished.iter().map(ToString::to_string).collect());
        let entered = (!moved.entered.is_empty())
            .then(|| moved.entered.iter().map(ToString::to_string).collect());
        Ok(CardMoveOutput {
            actor: moved.actor.as_str().to_owned(),
            changed: moved.changed,
            finished,
            entered,
            queue_warning: moved.queue_warning,
            state: CardStateOutput {
                queue_push_failed: moved.queue_push_failed,
                ..card_state(step.card_key, moved.card, needs_you)
            },
        })
    }

    async fn apply_archive(
        &self,
        work: &WorkGraph,
        step: ArchiveStep,
    ) -> Result<CardStateOutput, CardToolError> {
        let card = self.existing_card(work, step.tool, &step.card_key).await?;
        // Own was checked against the first writer. Adoption is the one change
        // that can take ownership away before this version-checked write.
        if step.reach == Some(ArchiveReach::Own) && card.effective_maker(&step.author).is_system() {
            return Err(CardToolError::ArchiveNotOwned {
                tool: step.tool,
                author: step.author.as_str().to_owned(),
                card_key: step.card_key,
            });
        }
        let written = self
            .board_for(step.tool)?
            .archive_outcome(&card, &step.author, step.archived)
            .await
            .map_err(|source| CardToolError::board(step.tool, source))?;
        Ok(CardStateOutput {
            queue_push_failed: written.queue_push_failed,
            ..card_state(step.card_key, written.card, None)
        })
    }

    async fn apply_ask(
        &self,
        work: &WorkGraph,
        step: AskStep,
    ) -> Result<CardWriteOutput, CardToolError> {
        const TOOL: &str = "hylla_question_ask";
        let refuse = |source| CardToolError::refused_or_work(TOOL, source);
        let copies = step.links.copies;
        // A refusal before the question lands leaves no copy made for one of its links.
        let unlinked = |e: CardToolError| {
            remove_link_copies(&copies);
            e
        };
        let limits = self.limits_for(TOOL).map_err(unlinked)?;
        let notify = if tells_developer(&step.question.to) {
            Some(self.notify_for(TOOL).map_err(unlinked)?)
        } else {
            None
        };
        let card = self
            .existing_card(work, TOOL, &step.card_key)
            .await
            .map_err(unlinked)?;
        let key = step.question.key.clone();
        let author = step.question.author.clone();
        let not_held = step.not_held;
        // Copied in before the question is written, so a copy that fails
        // writes no question.
        let landed = land_files(work, TOOL, step.files).await.map_err(unlinked)?;
        let asked = match work
            .ask_with_links(
                &card.id,
                step.question,
                limits,
                &step.related,
                step.links.links,
            )
            .await
        {
            Ok(asked) => asked,
            Err(source) => {
                landed.discard();
                return Err(unlinked(refuse(source)));
            }
        };
        // Attached before the push, so the question a tap opens already shows them.
        attach_files(work, TOOL, &asked.id, &author, landed.files).await?;
        let pushed = match notify {
            Some(notify) => self.push_question(work, notify, &asked).await,
            None => ELSEWHERE,
        };
        Ok(CardWriteOutput {
            node_id: asked.id.to_string(),
            key,
            kind: WorkNodeKind::Question.as_str().to_owned(),
            card_id: step.card_key,
            author: asked.author.as_str().to_owned(),
            notify: Some(pushed),
            needs_you: None,
            not_held,
        })
    }

    /// Makes `card`, which just entered `column`, answerable: the question it
    /// already raised about itself, open or answered, else a new one, pushed
    /// like any question to the developer. So a card asks once.
    #[allow(clippy::too_many_arguments)]
    async fn raise_needs_you(
        &self,
        tool: &'static str,
        work: &WorkGraph,
        limits: &WorkLimits,
        notify: &hylla_config::NotifyConfig,
        card_key: &str,
        column: &str,
        card: &WorkNode,
        author: Author,
    ) -> Result<NeedsYouOutput, CardToolError> {
        let not_raised = |source: WorkError| {
            if source.is_row_failure() {
                tracing::error!(tool, error = %source, "{BOARD_DATA_FAILED}");
                return CardToolError::NeedsYouRowUnreadable {
                    tool,
                    card_id: card_key.to_owned(),
                    column: column.to_owned(),
                };
            }
            log_raw_cas_refusal(tool, &source);
            CardToolError::NeedsYouNotRaised {
                tool,
                card_id: card_key.to_owned(),
                column: column.to_owned(),
                source: Box::new(source),
            }
        };
        if let Some(raised) = work
            .raised_card_question(&card.id)
            .await
            .map_err(not_raised)?
        {
            return Ok(NeedsYouOutput {
                question_id: raised.to_string(),
                raised: false,
                notify: None,
            });
        }
        let asked = work
            .ask_about_card(
                card,
                author,
                limits,
                self.terminal_identity().map(str::to_owned),
            )
            .await
            .map_err(not_raised)?;
        let pushed = self.push_question(work, notify, &asked).await;
        Ok(NeedsYouOutput {
            question_id: asked.id.to_string(),
            raised: true,
            notify: Some(pushed),
        })
    }

    pub(crate) async fn run_card_create(
        &self,
        params: CardCreateParams,
    ) -> Result<CardWriteOutput, CardToolError> {
        const TOOL: &str = "hylla_card_create";
        self.refuse_pinned(TOOL)?;
        let work = self.work_for(TOOL)?;
        let mut plan = BoardPlan::default();
        let mut step = self
            .plan_create(
                work,
                &mut plan,
                &params.author,
                params.card_id,
                params.column,
                params.title,
                params.body,
                params.refs,
                params.work_refs,
                params.parent_card_id,
                params.to,
                params.ask,
            )
            .await?;
        // Probed before any write, so a bad path refuses with nothing written.
        step.files = self.probe_files(TOOL, params.attachments).await?;
        if params.links.iter().any(is_mention) {
            check_wire_text(TOOL, None, &step.new.body, &params.links)?;
        }
        step.links = self.wire_links(TOOL, work, None, params.links).await?;
        self.apply_create(work, &mut plan, step).await
    }

    pub(crate) async fn run_card_move(
        &self,
        params: CardMoveParams,
    ) -> Result<CardMoveOutput, CardToolError> {
        const TOOL: &str = "hylla_card_move";
        self.refuse_pinned(TOOL)?;
        let work = self.work_for(TOOL)?;
        let mut plan = BoardPlan::default();
        let step = self
            .plan_move(
                work,
                &mut plan,
                &params.author,
                params.card_key,
                params.column,
                params.position,
                params.ask,
            )
            .await?;
        self.apply_move(work, &mut plan, step).await
    }

    /// A card the orchestrator names, as it reaches it, with who writes.
    async fn board_card(
        &self,
        tool: &'static str,
        card_key: &str,
        author: &str,
    ) -> Result<(String, WorkNode, Author), CardToolError> {
        self.refuse_pinned(tool)?;
        let work = self.work_for(tool)?;
        let card_key = self.reached(tool, Some(card_key))?.to_owned();
        let author = self.writer(tool, author).await?;
        let card = self.existing_card(work, tool, &card_key).await?;
        Ok((card_key, card, author))
    }

    /// Writes who owes and does one duty on a card, and its place in the queue,
    /// with anything the write hands over. The card and each blocker are
    /// reached as any card the caller names is: one out of the caller's sight is
    /// refused as a key naming nothing. A new assignee is addressed as a `to`
    /// write's recipient is, so no one is handed work no session can take.
    pub(crate) async fn run_assignment_set(
        &self,
        params: AssignmentSetParams,
    ) -> Result<AssignmentOutput, CardToolError> {
        const TOOL: &str = "hylla_assignment_set";
        if let Some(handle) = params.close_handle.clone() {
            return self.close_hidden_row(TOOL, handle, params).await;
        }
        if let Some(row) = params.repair_row.clone() {
            return self.repair_bad_row(TOOL, row, params).await;
        }
        let Some(named) = params.card_key.clone() else {
            return Err(CardToolError::refused_or_work(
                TOOL,
                WorkError::BadAssignment {
                    reason:
                        "a write names card_key; only close_handle and repair_row go without it"
                            .to_owned(),
                },
            ));
        };
        let (key, card, author) = match self.board_card(TOOL, &named, &params.author).await {
            Ok((key, card, author)) => (key, card.id, author),
            Err(missing @ CardToolError::CardNotFound { .. }) => {
                let Some(card) = self.card_a_duty_outlived(TOOL, &named, &params).await? else {
                    return Err(missing);
                };
                let author = self.writer(TOOL, params.author.clone()).await?;
                (named, card, author)
            }
            Err(other) => return Err(other),
        };
        let work = self.work_for(TOOL)?;
        let limits = self.limits_for(TOOL)?;
        let declared = self.queue_declared(TOOL).await?;
        // The holder lifts holds, and a name in the arguments proves nothing, so
        // writing as it takes the live lock on it. A plain serve keeps its other
        // writes, and the work rule refuses those over a hold.
        if declared.queue.holds(&declared.names, author.as_str())
            && !self.serve_is_holder(&declared)
        {
            return Err(self.holder_not_bound(TOOL, &declared));
        }
        // A serve bound to a channel speaks for that session and no other.
        if let Some(channel) = &self.board_channel
            && declared.names.current(channel.author().as_str())
                != declared.names.current(author.as_str())
        {
            return Err(CardToolError::refused_or_work(
                TOOL,
                WorkError::BadAssignment {
                    reason: format!(
                        "this serve speaks for {}, so it cannot write as {}",
                        channel.author().as_str(),
                        author.as_str()
                    ),
                },
            ));
        }
        let known = match &params.assignee {
            Some(name) => {
                channel_name(TOOL, name)?;
                self.known_besides_sessions(TOOL, Some(&card)).await?
            }
            None => Vec::new(),
        };
        // Read before the write, so a read failure cannot report a landed write
        // as a refused one. Each named blocker is read, since the answer says whether
        // the caller sees it.
        let named: Vec<NodeId> = params
            .blocked_by
            .iter()
            .filter_map(|named| {
                if named.contains('/') {
                    Some(super::search::parse_node_id(named.as_str()))
                } else {
                    work.id_for(WorkNodeKind::Card, named).ok()
                }
            })
            .collect();
        let head = work
            .queue_view(&named)
            .await
            .map_err(|source| CardToolError::work(TOOL, source))?;
        let current = work
            .assignment(&card, params.duty.as_deref())
            .await
            .map_err(|source| CardToolError::work(TOOL, source))?;
        let held = current
            .as_ref()
            .map_or(&[][..], |row| row.record.blocked_by.as_slice());
        let mut blocked_by = Vec::with_capacity(params.blocked_by.len());
        for named in &params.blocked_by {
            blocked_by.push(self.queue_blocker(work, TOOL, named, &head, held).await?);
        }
        let base = params
            .version
            .as_deref()
            .map(|raw| {
                uuid::Uuid::parse_str(raw).map_err(|e| {
                    CardToolError::refused_or_work(
                        TOOL,
                        WorkError::BadAssignment {
                            reason: format!("{raw:?} is no assignment version: {e}"),
                        },
                    )
                })
            })
            .transpose()?;
        // Inherit only from the caller's version. The store checks it again at commit.
        let scope = match (params.scope, current.as_ref()) {
            (Some(text), _) => text,
            (None, Some(row)) if Some(row.version) == base => row.scope.clone(),
            (None, None) if base.is_none() => {
                return Err(CardToolError::refused_or_work(
                    TOOL,
                    WorkError::BadAssignment {
                        reason: "a new assignment needs scope".to_owned(),
                    },
                ));
            }
            (None, other) => {
                return Err(CardToolError::refused_or_work(
                    TOOL,
                    WorkError::AssignmentDrift {
                        current: other.map(|row| row.version.to_string()),
                    },
                ));
            }
        };
        let written = work
            .assignment_set(
                hylla_work::AssignmentSet {
                    card,
                    duty: params.duty,
                    owner: params.owner,
                    assignee: params.assignee,
                    rank: params.rank,
                    state: params.state,
                    blocked_by,
                    scope,
                    author,
                },
                base,
                declared.rules(),
                &known,
                limits,
            )
            .await
            .map_err(|refused| match refused {
                hylla_work::AssignmentError::Stale { current } => CardToolError::refused_or_work(
                    TOOL,
                    WorkError::AssignmentDrift {
                        current: current.map(|now| now.version.to_string()),
                    },
                ),
                hylla_work::AssignmentError::Work(source) => {
                    CardToolError::refused_or_work(TOOL, source)
                }
            })?;
        let cleared = held
            .iter()
            .filter(|was| !head.ids_contains(was) && !written.record.blocked_by.contains(was))
            .count();
        let queue_warning = declared.finish_warning(&head, &written.id, &written.record.state);
        let mut output = declared.answer(&head, TOOL, |reader| {
            AssignmentOutput::of(key, written, reader)
        })?;
        output.gone_blockers_cleared = (cleared > 0).then_some(cleared);
        output.queue_warning = queue_warning;
        Ok(output)
    }

    /// The one route to a row whose key the writer may not be told. Only the queue's
    /// holder, on a serve holding that name, takes it. Everything that does not depend
    /// on the row is refused first, and whatever else a handle names gets one reply,
    /// which echoes nothing, so it cannot probe for a row.
    async fn close_hidden_row(
        &self,
        tool: &'static str,
        handle: String,
        params: AssignmentSetParams,
    ) -> Result<AssignmentOutput, CardToolError> {
        self.refuse_pinned(tool)?;
        let refused = |reason: &str| {
            CardToolError::refused_or_work(
                tool,
                WorkError::BadAssignment {
                    reason: reason.to_owned(),
                },
            )
        };
        if params.repair_row.is_some() || params.names_more_than_a_finish() {
            return Err(refused(
                "close_handle goes with author and state and no other argument",
            ));
        }
        let work = self.work_for(tool)?;
        let limits = self.limits_for(tool)?;
        let author = self.writer(tool, params.author).await?;
        let declared = self.queue_declared(tool).await?;
        self.check_holder_writes(tool, &author, &declared)?;
        // No row's version is the nil id, so a handle that is no uuid names nothing too.
        let handle = uuid::Uuid::parse_str(&handle).unwrap_or(uuid::Uuid::nil());
        work.close_hidden_row(handle, &params.state, author, declared.rules(), limits)
            .await
            .map_err(|source| CardToolError::refused_or_work(tool, source))?
            .map(AssignmentOutput::closed)
            .ok_or_else(|| {
                refused("close_handle names no row you can close; read hylla_board_holes again")
            })
    }

    /// The one route to a row that cannot be read, which no other write can reach since
    /// each decodes what it writes over. Only the queue's holder, on a serve holding that
    /// name, takes it, and it is refused before any row is read. A row that reads, and an
    /// id naming nothing, get one reply, which echoes nothing, so this cannot probe.
    async fn repair_bad_row(
        &self,
        tool: &'static str,
        row: String,
        params: AssignmentSetParams,
    ) -> Result<AssignmentOutput, CardToolError> {
        self.refuse_pinned(tool)?;
        let refused = |reason: &str| {
            CardToolError::refused_or_work(
                tool,
                WorkError::BadAssignment {
                    reason: reason.to_owned(),
                },
            )
        };
        if params.names_more_than_a_finish() {
            return Err(refused(
                "repair_row goes with author and state and no other argument",
            ));
        }
        let work = self.work_for(tool)?;
        let author = self.writer(tool, params.author).await?;
        let declared = self.queue_declared(tool).await?;
        self.check_holder_writes(tool, &author, &declared)?;
        let id = super::search::parse_node_id(row);
        let repaired = work
            .repair_bad_row(&id, &params.state, author.clone(), declared.rules())
            .await
            .map_err(|source| CardToolError::refused_or_work(tool, source))?
            .ok_or_else(|| refused("repair_row names no row that needs repair"))?;
        // The repair has landed, so a push that cannot finish says so beside it, as a
        // move does, and another bad row is named here for the same repair.
        let queue_push_failed = work
            .queue_released(&id, author.as_str(), declared.rules())
            .await
            .err()
            .map(|failed| failed.to_string());
        Ok(AssignmentOutput {
            queue_push_failed,
            repair_warning: Some(REPAIR_WARNING.to_owned()),
            ..AssignmentOutput::closed(repaired)
        })
    }

    /// Refuses a writer who is not the queue's holder, or a serve not holding its name:
    /// a name in the arguments proves nothing, so writing as it takes the live lock.
    fn check_holder_writes(
        &self,
        tool: &'static str,
        author: &Author,
        declared: &QueueDeclared,
    ) -> Result<(), CardToolError> {
        let current = declared.names.current(author.as_str());
        let speaks_as_author = self
            .board_channel
            .as_ref()
            .is_some_and(|channel| channel.author().as_str() == current);
        if !speaks_as_author || !self.serve_is_holder(declared) {
            return Err(self.holder_not_bound(tool, declared));
        }
        Ok(())
    }

    /// The session a move speaks for: this serve's channel author, when the report's
    /// own holder check would let it report. A serve with no channel, or no queue
    /// declared, speaks for no one, and its move stops work as any other move does.
    async fn move_speaks_for(&self, tool: &'static str) -> Option<Author> {
        let channel = self.board_channel.as_ref()?;
        let declared = self.queue_declared(tool).await.ok()?;
        let who = channel.author();
        let holds = declared.queue.holds(&declared.names, who.as_str());
        if holds && !self.serve_is_holder(&declared) {
            return None;
        }
        Some(who.clone())
    }

    /// Whether this serve is one the queue's holders write through
    /// ([`crate::board_channel::BoardChannel::serve_is_holder`]); a serve with no
    /// channel never is.
    fn serve_is_holder(&self, declared: &QueueDeclared) -> bool {
        self.board_channel
            .as_ref()
            .is_some_and(|channel| channel.serve_is_holder(&declared.names, &declared.queue))
    }

    /// The refusal of a write as the queue's holder through this serve.
    fn holder_not_bound(&self, tool: &'static str, declared: &QueueDeclared) -> CardToolError {
        CardToolError::HolderNotBound {
            tool,
            reason: crate::board_channel::holder_not_bound_reason(
                self.board_channel.as_ref(),
                &declared.names,
                &declared.queue,
            ),
        }
    }

    /// The id of the card this write closes a duty on, when the card is no
    /// longer on the board, its last column is one the caller may see, its duty
    /// was written and the state given finishes it: the one write a duty on a gone
    /// card may take, since no other could ever end it. `None` for anything else, a
    /// private card included, which stays a key naming nothing, so a guessed key
    /// learns nothing of a row from this tool.
    async fn card_a_duty_outlived(
        &self,
        tool: &'static str,
        named: &str,
        params: &AssignmentSetParams,
    ) -> Result<Option<NodeId>, CardToolError> {
        let work = self.work_for(tool)?;
        let Ok(id) = work.id_for(WorkNodeKind::Card, named) else {
            return Ok(None);
        };
        match work.node(&id).await {
            Err(WorkError::Storage(hylla_storage::StorageError::NodeNotFound { .. })) => {}
            Ok(_) => return Ok(None),
            Err(source) => return Err(CardToolError::work(tool, source)),
        }
        // Before the place, which reads this card's history: a mistyped key in another
        // state need not pay for it.
        let finishes = self
            .board_queue(tool)
            .await?
            .state(&params.state)
            .is_some_and(|state| state.means == hylla_settings::QueueStateMeans::Finished);
        if !finishes {
            return Ok(None);
        }
        let place = work
            .gone_card_place(&id)
            .await
            .map_err(|source| CardToolError::work(tool, source))?;
        let Some(place) = place else {
            return Ok(None);
        };
        if !self.sight(tool).await?.sees_place(Place::GoneCard {
            column: place.column.as_deref(),
        }) {
            return Ok(None);
        }
        let duty = work
            .assignment(&id, params.duty.as_deref())
            .await
            .map_err(|source| CardToolError::work(tool, source))?;
        Ok(duty.map(|_| id))
    }

    /// The declared queue, and what this serve's caller goes by when it reads
    /// or writes it.
    async fn queue_declared(&self, tool: &'static str) -> Result<QueueDeclared, CardToolError> {
        let queue = self.board_queue(tool).await?;
        let db = self
            .settings_db()
            .map_err(|_| CardToolError::SettingsNotConfigured { tool })?;
        let names = db
            .board_names()
            .await
            .map_err(|source| CardToolError::settings(tool, READING_NAMES, source))?;
        // An alias or an approval can land after a queue was checked, and a holder
        // no escalation can reach must never read as a working queue.
        queue
            .check_names(&names)
            .map_err(|source| CardToolError::settings(tool, READING_QUEUE, source))?;
        let columns = hylla_work::board_columns(db)
            .await
            .map_err(|source| CardToolError::settings(tool, READING_COLUMNS, source))?;
        let settled = hylla_work::board_settled(db)
            .await
            .map_err(|source| CardToolError::settings(tool, READING_SETTLED, source))?;
        Ok(QueueDeclared {
            queue,
            sight: Sight::of(Reader::Agent, &columns),
            names,
            columns,
            settled,
        })
    }

    /// The declared queue. An absent row refuses, so a queue never declared
    /// cannot read as an empty one.
    async fn board_queue(
        &self,
        tool: &'static str,
    ) -> Result<hylla_settings::BoardQueue, CardToolError> {
        let db = self
            .settings_db()
            .map_err(|_| CardToolError::SettingsNotConfigured { tool })?;
        db.board_queue()
            .await
            .map_err(|source| CardToolError::settings(tool, READING_QUEUE, source))?
            .ok_or_else(|| {
                CardToolError::refused_or_work(
                    tool,
                    WorkError::BadAssignment {
                        reason: format!(
                            "the board's queue is not declared; set `{}`",
                            hylla_settings::BOARD_QUEUE_KEY
                        ),
                    },
                )
            })
    }

    /// The name a queue tool acts as: this serve's own channel author, never
    /// one the caller names. A serve with no channel, or pinned to a card, has
    /// no queue.
    fn queue_author(&self, tool: &'static str) -> Result<String, CardToolError> {
        if let Some(pin) = self.card_pin() {
            return Err(CardToolError::QueuePinned {
                tool,
                pinned: pin.card_id().to_owned(),
            });
        }
        Ok(self
            .board_channel
            .as_ref()
            .ok_or(CardToolError::BoardChannelOff { tool })?
            .author()
            .as_str()
            .to_owned())
    }

    /// Whether `declared`'s sight is still what the board declares, read now. A
    /// queue read takes its sight before the rows it judges, so it asks this after
    /// its last read of rows and answers only on a yes: its rows are then judged by
    /// a sight read after them, and a column turned private in between hands
    /// nothing over.
    async fn sight_stands(
        &self,
        tool: &'static str,
        declared: &QueueDeclared,
    ) -> Result<bool, CardToolError> {
        Ok(self.sight(tool).await? == declared.sight)
    }

    /// What this serve's agent does next. Reserves nothing.
    pub(crate) async fn run_board_next(&self) -> Result<BoardNextOutput, CardToolError> {
        self.board_next_after_sight(|| async {}).await
    }

    /// [`run_board_next`](Self::run_board_next), with `between` run in each try,
    /// after its read of the caller's sight and before the rows it judges are
    /// read: where a column can turn private unseen by that sight.
    async fn board_next_after_sight<F, Fut>(
        &self,
        between: F,
    ) -> Result<BoardNextOutput, CardToolError>
    where
        F: Fn() -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        const TOOL: &str = "hylla_board_next";
        let who = self.queue_author(TOOL)?;
        let work = self.work_for(TOOL)?;
        for _ in 0..SIGHT_TRIES {
            let declared = self.queue_declared(TOOL).await?;
            between().await;
            let next = work
                .queue_next(&who, declared.rules())
                .await
                .map_err(|source| CardToolError::refused_or_work(TOOL, source))?;
            let answer = next_answer(work, &declared, TOOL, &who, next).await?;
            if self.sight_stands(TOOL, &declared).await? {
                return Ok(answer);
            }
        }
        Err(sight_kept_changing(TOOL))
    }

    /// Every queue defect the orchestrator can see, without a cap. Writes nothing
    /// to the board or its settings: no receipt, no claim on any name, no
    /// projection refresh. It reads no channel, so a plain serve can answer it, though
    /// only a serve holding the queue's holder's name is told of hidden rows.
    pub(crate) async fn run_board_holes(&self) -> Result<BoardHolesOutput, CardToolError> {
        self.board_holes_after_sight(|| async {}).await
    }

    /// [`run_board_holes`](Self::run_board_holes), with `between` run in each try,
    /// after its read of the caller's sight and before the rows it judges are
    /// read: where a column can turn private unseen by that sight.
    async fn board_holes_after_sight<F, Fut>(
        &self,
        between: F,
    ) -> Result<BoardHolesOutput, CardToolError>
    where
        F: Fn() -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        const TOOL: &str = "hylla_board_holes";
        self.refuse_pinned(TOOL)?;
        let work = self.work_for(TOOL)?;
        let dir = self.board_sessions_dir.as_deref();
        for _ in 0..SIGHT_TRIES {
            let declared = self.queue_declared(TOOL).await?;
            between().await;
            let developer = Author::new(hylla_work::DEVELOPER)
                .map_err(|source| CardToolError::work(TOOL, source))?;
            // What delivery skips can never be received, so no session reads as quiet over it.
            let delivery = self
                .settings_db()
                .map_err(|_| CardToolError::SettingsNotConfigured { tool: TOOL })?
                .require_board_delivery()
                .await
                .map_err(|source| {
                    CardToolError::settings(TOOL, "reading board delivery exclusions", source)
                })?;
            // One read gives one answer per session, however many duties it holds.
            let mut read: HashMap<String, hylla_work::HoleEvidence> = HashMap::new();
            let holes = work
                .board_holes(
                    Some(declared.rules()),
                    &developer,
                    self.holes_clock,
                    |assignment, head, now| {
                        let Some(assignee) = assignment.record.assignee.as_deref() else {
                            return Ok(hylla_work::HoleEvidence::default());
                        };
                        let current = declared.names.current(assignee);
                        if let Some(known) = read.get(current) {
                            return Ok(known.clone());
                        }
                        let evidence = hole_evidence(head, current, dir, &declared, &delivery, now);
                        read.insert(current.to_owned(), evidence.clone());
                        Ok(evidence)
                    },
                )
                .await
                .map_err(|source| CardToolError::queue_read(TOOL, source))?;
            if self.sight_stands(TOOL, &declared).await? {
                let holder_reads = self.serve_is_holder(&declared);
                return Ok(BoardHolesOutput {
                    snapshot: write_number(holes.snapshot),
                    rows: holes.rows.into_iter().map(Into::into).collect(),
                    unknown_evidence: holes.unknown_evidence.into_iter().map(Into::into).collect(),
                    hidden_rows: if holder_reads {
                        holes.hidden.into_iter().map(Into::into).collect()
                    } else {
                        Vec::new()
                    },
                    hidden_rows_withheld: !holder_reads,
                });
            }
        }
        Err(sight_kept_changing(TOOL))
    }

    /// The whole queue as the orchestrator can see it, a row per duty. Writes
    /// nothing to the board or its settings.
    pub(crate) async fn run_board_queue(
        &self,
        params: BoardQueueParams,
    ) -> Result<BoardQueueOutput, CardToolError> {
        self.board_queue_after_sight(params, || async {}).await
    }

    /// [`run_board_queue`](Self::run_board_queue), with `between` run in each try,
    /// after its read of the caller's sight and before the rows it judges are
    /// read: where a column can turn private unseen by that sight.
    async fn board_queue_after_sight<F, Fut>(
        &self,
        params: BoardQueueParams,
        between: F,
    ) -> Result<BoardQueueOutput, CardToolError>
    where
        F: Fn() -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        const TOOL: &str = "hylla_board_queue";
        self.refuse_pinned(TOOL)?;
        if params.limit == Some(0) {
            return Err(CardToolError::ZeroLimit { tool: TOOL });
        }
        let work = self.work_for(TOOL)?;
        let mut read = None;
        for _ in 0..SIGHT_TRIES {
            let declared = self.queue_declared(TOOL).await?;
            between().await;
            let cursor = params
                .cursor
                .as_deref()
                .map(hylla_work::QueueCursor::parse)
                .transpose()
                .map_err(|source| CardToolError::queue_read(TOOL, source))?;
            let page = work
                .queue_rows(
                    Some(declared.rules()),
                    cursor.as_ref(),
                    params.limit.map(|limit| limit as usize),
                )
                .await
                .map_err(|source| CardToolError::queue_read(TOOL, source))?;
            if self.sight_stands(TOOL, &declared).await? {
                read = Some((declared, page));
                break;
            }
        }
        let Some((declared, page)) = read else {
            return Err(sight_kept_changing(TOOL));
        };
        let current =
            |name: Option<String>| name.map(|name| declared.names.current(&name).to_owned());
        let rows: Vec<BoardQueueRowDto> = page
            .rows
            .into_iter()
            .map(|row| {
                let record = row.assignment.record;
                BoardQueueRowDto {
                    scope: params.include_scope.then_some(row.assignment.scope),
                    assignment_id: row.assignment.id.to_string(),
                    version: row.assignment.version.to_string(),
                    card_id: row.card_key,
                    card_version: row.card_version.to_string(),
                    card_on_board: row.card_on_board,
                    duty: record.duty,
                    owner: current(record.owner),
                    assignee: current(record.assignee),
                    rank: record.rank,
                    state: record.state,
                    blocked_by: row.blocked_by.iter().map(ToString::to_string).collect(),
                    blocked_out_of_sight: row.blocked_out_of_sight,
                    note: record.note,
                    held_by: current(record.held_by),
                    started_by: current(record.started_by),
                }
            })
            .collect();
        Ok(BoardQueueOutput {
            snapshot: write_number(page.snapshot),
            coverage: "bounded_by_sight".to_owned(),
            rows,
            truncated: page.truncated,
            next_cursor: page.next.map(|cursor| cursor.to_string()),
        })
    }

    /// This serve's agent says it is free: what it does next, handed over.
    pub(crate) async fn run_board_available(&self) -> Result<BoardNextOutput, CardToolError> {
        self.board_available_after_sight(|| async {}).await
    }

    /// [`run_board_available`](Self::run_board_available), with `between` run
    /// in each try, after its read of the caller's sight and before the rows it
    /// judges are read: where a column can turn private unseen by that sight.
    ///
    /// Asking again answers the same and hands nothing over twice, so a sight
    /// that moved is answered by asking again under the new one.
    async fn board_available_after_sight<F, Fut>(
        &self,
        between: F,
    ) -> Result<BoardNextOutput, CardToolError>
    where
        F: Fn() -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        const TOOL: &str = "hylla_board_available";
        let who = self.queue_author(TOOL)?;
        let work = self.work_for(TOOL)?;
        for _ in 0..SIGHT_TRIES {
            let declared = self.queue_declared(TOOL).await?;
            between().await;
            let next = work
                .queue_available(&who, declared.rules())
                .await
                .map_err(|source| CardToolError::refused_or_work(TOOL, source))?;
            let answer = next_answer(work, &declared, TOOL, &who, next).await?;
            if self.sight_stands(TOOL, &declared).await? {
                return Ok(answer);
            }
        }
        Err(sight_kept_changing(TOOL))
    }

    /// This serve's agent says where its assignment stands.
    pub(crate) async fn run_assignment_report(
        &self,
        params: AssignmentReportParams,
    ) -> Result<AssignmentOutput, CardToolError> {
        const TOOL: &str = "hylla_assignment_report";
        let who = self.queue_author(TOOL)?;
        let work = self.work_for(TOOL)?;
        let limits = self.limits_for(TOOL)?;
        let declared = self.queue_declared(TOOL).await?;
        // A serve keeps the name it started under, and an alias landing since can
        // make that name mean the holder. Reporting as the holder takes its lock
        // here too, or the report would clear a hold the set route refuses.
        if declared.queue.holds(&declared.names, &who) && !self.serve_is_holder(&declared) {
            return Err(self.holder_not_bound(TOOL, &declared));
        }
        let invalid = |reason: String| {
            CardToolError::refused_or_work(TOOL, WorkError::BadAssignment { reason })
        };
        let version = uuid::Uuid::parse_str(&params.version)
            .map_err(|e| invalid(format!("{:?} is no version: {e}", params.version)))?;
        let id = super::search::parse_node_id(params.assignment_id);
        let head = work
            .queue_view(&[])
            .await
            .map_err(|source| CardToolError::work(TOOL, source))?;
        let reported = work
            .assignment_report(
                &who,
                &id,
                version,
                &params.state,
                params.note,
                declared.rules(),
                limits,
            )
            .await
            .map_err(|source| CardToolError::refused_or_work(TOOL, source))?;
        let mut output = declared.answer(&head, TOOL, |reader| {
            AssignmentOutput::of_node(reported, reader)
        })?;
        output.queue_warning = declared.finish_warning(&head, &id, &params.state);
        Ok(output)
    }

    /// The node id a named blocker means: a card's key or id, or the id of an
    /// assignment or question on a card the caller sees. A blocker the row holds
    /// that is no longer on the board may be kept by naming it, and an unfinished
    /// duty whose card went may be named, since only finishing can end it.
    /// Anything else is refused as naming nothing, so a private one gives nothing
    /// away.
    async fn queue_blocker(
        &self,
        work: &WorkGraph,
        tool: &'static str,
        named: &str,
        head: &WorkHead,
        held: &[NodeId],
    ) -> Result<NodeId, CardToolError> {
        let refused = || {
            CardToolError::refused_or_work(
                tool,
                WorkError::BadAssignment {
                    reason: format!("blocker {named:?} names no card, assignment or question"),
                },
            )
        };
        if !named.contains('/') {
            if let Some(kept) = held.iter().find(|was| {
                !head.ids_contains(was)
                    && WorkNodeKind::of_id(was) == Some(WorkNodeKind::Card)
                    && was.as_str().rsplit('/').next() == Some(named)
            }) {
                return Ok(kept.clone());
            }
            return self
                .existing_card(work, tool, named)
                .await
                .map(|card| card.id)
                .map_err(|e| match e {
                    CardToolError::CardNotFound { .. } => refused(),
                    other => other,
                });
        }
        let id = super::search::parse_node_id(named);
        if held.contains(&id) && !head.ids_contains(&id) {
            return Ok(id);
        }
        let sees = match WorkNodeKind::of_id(&id) {
            Some(WorkNodeKind::Card) => {
                let key = id.as_str().rsplit('/').next().unwrap_or_default();
                self.existing_card(work, tool, key).await.is_ok()
            }
            Some(WorkNodeKind::Question) => {
                head.ids_contains(&id)
                    && self
                        .sight(tool)
                        .await?
                        .sees(head, None, Subject::Entry(&id))
                        .map_err(|e| CardToolError::work(tool, e))?
            }
            Some(WorkNodeKind::Assignment) => match work.node(&id).await {
                Ok(node) => match node.assignment {
                    Some(record) => {
                        // This row can be newer than the view, so the view's silence
                        // about its card does not say that card is gone.
                        match work.node(&record.card).await {
                            Ok(_) => {
                                let card =
                                    record.card.as_str().rsplit('/').next().unwrap_or_default();
                                self.existing_card(work, tool, card).await.is_ok()
                            }
                            Err(WorkError::Storage(
                                hylla_storage::StorageError::NodeNotFound { .. },
                            )) => {
                                // A guessed id on a row out of sight must read as naming
                                // nothing, or its reply tells the row exists.
                                let place = work
                                    .gone_card_place(&record.card)
                                    .await
                                    .map_err(|source| CardToolError::work(tool, source))?;
                                match place {
                                    Some(place) => {
                                        self.sight(tool).await?.sees_place(Place::GoneCard {
                                            column: place.column.as_deref(),
                                        })
                                    }
                                    None => false,
                                }
                            }
                            Err(source) => return Err(CardToolError::work(tool, source)),
                        }
                    }
                    None => false,
                },
                Err(WorkError::Storage(hylla_storage::StorageError::NodeNotFound { .. })) => false,
                Err(source) => return Err(CardToolError::work(tool, source)),
            },
            _ => false,
        };
        if sees { Ok(id) } else { Err(refused()) }
    }

    pub(crate) async fn run_card_pin(
        &self,
        params: CardPinParams,
    ) -> Result<CardStateOutput, CardToolError> {
        const TOOL: &str = "hylla_card_pin";
        let (key, card, author) = self
            .board_card(TOOL, &params.card_key, &params.author)
            .await?;
        let pinned = self
            .board_for(TOOL)?
            .pin(&card, &author, params.pinned)
            .await
            .map_err(|source| CardToolError::board(TOOL, source))?;
        Ok(card_state(key, pinned, None))
    }

    pub(crate) async fn run_card_edit(
        &self,
        params: CardEditParams,
    ) -> Result<CardStateOutput, CardToolError> {
        const TOOL: &str = "hylla_card_edit";
        let (key, mut card, author) = self
            .board_card(TOOL, &params.card_key, &params.author)
            .await?;
        // Anchored on the version the caller read, so an edit of a card
        // changed since drifts instead of overwriting what it never saw.
        if let Some(version) = &params.version {
            card = self
                .work_for(TOOL)?
                .as_shown(&card.id, version)
                .await
                .map_err(|source| CardToolError::refused_or_work(TOOL, source))?;
        }
        let limits = self.limits_for(TOOL)?;
        let board = self.board_for(TOOL)?;
        if params.make_project_owned {
            if params.title.is_some()
                || params.body.is_some()
                || params.links.is_some()
                || params.to.is_some()
                || params.editors.is_some()
            {
                return Err(CardToolError::board(TOOL, BoardControlError::EditorsRefused {
                    reason: "Give make_project_owned on its own, without title, body, links, to or editors".into(),
                }));
            }
            let changed = board
                .make_project_owned(&card, &author)
                .await
                .map_err(|source| CardToolError::board(TOOL, source))?;
            return Ok(card_state(key, changed, None));
        }
        if let Some(editors) = params.editors {
            if params.title.is_some()
                || params.body.is_some()
                || params.links.is_some()
                || params.to.is_some()
            {
                return Err(CardToolError::refused_or_work(
                    TOOL,
                    WorkError::BadRecipient {
                        name: editors.join(", "),
                        reason: "change editors on its own, not with title, body, links or to, so each change has its own line in the thread",
                    },
                ));
            }
            let changed = board
                .set_editors(&card, &author, editors)
                .await
                .map_err(|source| CardToolError::board(TOOL, source))?;
            return Ok(card_state(key, changed, None));
        }
        if let Some(to) = params.to {
            if params.title.is_some() || params.body.is_some() || params.links.is_some() {
                return Err(CardToolError::refused_or_work(
                    TOOL,
                    WorkError::BadRecipient {
                        name: to.join(", "),
                        reason: "change to on its own, not with title, body or links, so each change has its own line in the thread",
                    },
                ));
            }
            // Checked as the card's own picks are: against who made it, since
            // a card never reaches its maker.
            let maker = self
                .work_for(TOOL)?
                .maker(&card.id)
                .await
                .map_err(|source| CardToolError::work(TOOL, source))?;
            // Only a name this change adds is a new message: a name the card
            // already reaches is not checked again.
            let terms = SendTerms {
                reached: &card.to,
                ..SendTerms::default()
            };
            let Reached { to, not_held } = self
                .addressed(TOOL, &maker, to, Some(&card.id), terms)
                .await?;
            let changed = board
                .set_recipients_outcome(&card, &author, to)
                .await
                .map_err(|source| CardToolError::board(TOOL, source))?;
            return Ok(CardStateOutput {
                not_held,
                ..card_state(key, changed.card, None)
            });
        }
        if let Some(wire) = &params.links
            && wire.iter().any(is_mention)
        {
            let names = self
                .settings_db()
                .map_err(|_| CardToolError::SettingsNotConfigured { tool: TOOL })?
                .board_names()
                .await
                .map_err(|source| CardToolError::settings(TOOL, READING_NAMES, source))?;
            // Resolving known people is read-only. Let the writer compare the
            // resolved list, including a title edit that resends old links.
            if wire.iter().any(|l| matches!(&l.target, LinkTargetWire::Person { name } if names.id_of(name).is_none())) {
                check_wire_text(TOOL, None, params.body.as_deref().unwrap_or(&card.body), wire)?;
            }
        }
        let links = match params.links {
            Some(wire) => Some(
                self.wire_links(TOOL, self.work_for(TOOL)?, Some(&card.id), wire)
                    .await?,
            ),
            None => None,
        };
        let (item_links, copies) = match links {
            Some(WireLinks { links, copies }) => (Some(links), copies),
            None => (None, Vec::new()),
        };
        let edited = board
            .edit_with_links(
                &card,
                &author,
                params.title,
                params.body,
                item_links,
                limits,
            )
            .await
            .map_err(|source| {
                remove_link_copies(&copies);
                CardToolError::board(TOOL, source)
            })?;
        Ok(card_state(key, edited, None))
    }

    /// One card's text as the units a patch names, read from that card's row alone.
    pub(crate) async fn run_card_outline(
        &self,
        params: CardOutlineParams,
    ) -> Result<CardOutlineOutput, CardToolError> {
        const TOOL: &str = "hylla_card_outline";
        let work = self.work_for(TOOL)?;
        let key = self.reached(TOOL, Some(&params.card_key))?.to_owned();
        let card = self.existing_card(work, TOOL, &key).await?;
        let units = units::units(&card.body).map_err(|source| CardToolError::Unit {
            tool: TOOL,
            source: Box::new(source),
        })?;
        Ok(CardOutlineOutput {
            card_id: key,
            version: card.uuid.to_string(),
            units: units
                .into_iter()
                .map(|u| CardUnitDto {
                    kind: u.kind,
                    start_line: u.start_line,
                    end_line: u.end_line,
                    start_byte: u.start_byte,
                    end_byte: u.end_byte,
                    region_hash: u.region_hash,
                })
                .collect(),
        })
    }

    /// Changes a card's title, its text by unit and its links by key, as one card write.
    /// Every op resolves against the text at the version read before anything is written,
    /// and a link not named stays exactly as stored.
    pub(crate) async fn run_card_patch(
        &self,
        params: CardPatchParams,
    ) -> Result<CardStateOutput, CardToolError> {
        const TOOL: &str = "hylla_card_patch";
        let work = self.work_for(TOOL)?;
        let step = self
            .plan_patch(
                work,
                TOOL,
                &params.author,
                PatchRequest {
                    card_key: params.card_key,
                    version: params.version,
                    title: params.title,
                    ops: params.ops,
                    links_add: params.links_add,
                    links_remove: params.links_remove,
                },
                None,
            )
            .await?;
        self.apply_patch(step).await
    }

    fn patched_text(
        tool: &'static str,
        card: &WorkNode,
        ops: &[PatchOpWire],
        links_add: &[LinkWire],
        links_remove: &[String],
    ) -> Result<Option<String>, CardToolError> {
        let ops: Vec<units::Op<'_>> = ops
            .iter()
            .map(|op| units::Op {
                kind: match op.op {
                    PatchOpKind::Replace => units::OpKind::Replace,
                    PatchOpKind::InsertAfter => units::OpKind::InsertAfter,
                    PatchOpKind::InsertBefore => units::OpKind::InsertBefore,
                    PatchOpKind::Remove => units::OpKind::Remove,
                },
                hash: &op.unit.region_hash,
                lines: op.unit.lines.map(|l| (l.start, l.end)),
                text: op.text.as_deref(),
            })
            .collect();
        let body = if ops.is_empty() {
            None
        } else {
            Some(
                units::patched(&card.body, &ops).map_err(|source| CardToolError::Unit {
                    tool,
                    source: Box::new(source),
                })?,
            )
        };
        let kept = hylla_work::links_kept_by_key(
            &card.links,
            links_add.iter().map(|l| l.key.as_str()),
            links_remove,
        )
        .map_err(|source| CardToolError::refused_or_work(tool, WorkError::Link(source)))?;
        if body.as_ref().is_some_and(|b| b != &card.body)
            || !links_add.is_empty()
            || !links_remove.is_empty()
        {
            let keys = kept
                .iter()
                .map(|l| l.key.as_str())
                .chain(links_add.iter().map(|l| l.key.as_str()));
            hylla_work::check_link_text(None, body.as_deref().unwrap_or(&card.body), keys)
                .map_err(|source| CardToolError::refused_or_work(tool, WorkError::Link(source)))?;
        }
        Ok(body)
    }

    /// Checks a patch whole before anything is written: the card at the version read, every
    /// op resolved to one unit of its text, every key named, then the links added resolved,
    /// last, so a refusal above never leaves a copy made for one.
    async fn plan_patch(
        &self,
        work: &WorkGraph,
        tool: &'static str,
        author: &str,
        request: PatchRequest,
        planned: Option<(&BoardPlan, usize)>,
    ) -> Result<PatchStep, CardToolError> {
        let (key, card, author) = self.board_card(tool, &request.card_key, author).await?;
        // Anchored on the version the caller read, so a patch of a card changed since drifts
        // instead of splicing into text it never saw.
        let card = work
            .as_shown(&card.id, &request.version)
            .await
            .map_err(|source| CardToolError::refused_or_work(tool, source))?;
        // Every batch item but an ack reads its card through the plan, so a card in the plan
        // is one an earlier item may re-version before this edit lands. Acks write no card.
        if let Some((plan, _)) = planned
            && plan.cards.values().any(|c| c.id == card.id)
        {
            return Err(CardToolError::EditAfterBatchItem { tool, card_id: key });
        }
        let body = Self::patched_text(
            tool,
            &card,
            &request.ops,
            &request.links_add,
            &request.links_remove,
        )?;
        let links = self
            .wire_links_in_plan(tool, work, Some(&card.id), request.links_add, planned)
            .await?;
        Ok(PatchStep {
            tool,
            card_key: key,
            card,
            author,
            title: request.title,
            body,
            links,
            links_remove: request.links_remove,
        })
    }

    /// Writes a checked patch as one card write; a refusal removes the copies its links made.
    async fn apply_patch(&self, step: PatchStep) -> Result<CardStateOutput, CardToolError> {
        let PatchStep {
            tool,
            card_key,
            card,
            author,
            title,
            body,
            links,
            links_remove,
        } = step;
        let copies = links.copies;
        let unlinked = |e: CardToolError| {
            remove_link_copies(&copies);
            e
        };
        let limits = self.limits_for(tool).map_err(unlinked)?;
        let board = self.board_for(tool).map_err(unlinked)?;
        let patched = board
            .patch(
                &card,
                &author,
                hylla_work::CardPatch {
                    title,
                    body,
                    links_add: links.links,
                    links_remove,
                },
                limits,
            )
            .await
            .map_err(|source| unlinked(CardToolError::board(tool, source)))?;
        Ok(card_state(card_key, patched, None))
    }

    pub(crate) async fn run_card_style(
        &self,
        params: CardStyleParams,
    ) -> Result<CardStateOutput, CardToolError> {
        const TOOL: &str = "hylla_card_style";
        let (key, card, author) = self
            .board_card(TOOL, &params.card_key, &params.author)
            .await?;
        let cleared = |given: Option<String>| given.map(|v| Some(v).filter(|v| !v.is_empty()));
        let styled = self
            .board_for(TOOL)?
            .style(&card, &author, cleared(params.kind), cleared(params.colour))
            .await
            .map_err(|source| CardToolError::board(TOOL, source))?;
        Ok(card_state(key, styled, None))
    }

    /// Puts a card under another card, or takes it out from under its parent.
    /// The parent is reached and read as any card the caller names is, before
    /// anything is written: one in the person's own columns, or one the
    /// caller does not reach, is refused exactly as a key naming nothing.
    pub(crate) async fn run_card_reparent(
        &self,
        params: CardReparentParams,
    ) -> Result<CardStateOutput, CardToolError> {
        const TOOL: &str = "hylla_card_reparent";
        check_card_key(TOOL, "parent_card_key", &params.parent_card_key)?;
        let (key, mut card, author) = self
            .board_card(TOOL, &params.card_key, &params.author)
            .await?;
        let work = self.work_for(TOOL)?;
        if let Some(version) = &params.version {
            card = work
                .as_shown(&card.id, version)
                .await
                .map_err(|source| CardToolError::refused_or_work(TOOL, source))?;
        }
        let parent = if params.parent_card_key.is_empty() {
            None
        } else {
            let parent_key = self
                .reached(TOOL, Some(&params.parent_card_key))?
                .to_owned();
            Some(self.existing_card(work, TOOL, &parent_key).await?.id)
        };
        let moved = self
            .board_for(TOOL)?
            .reparent(&card, &author, parent.as_ref())
            .await
            .map_err(|source| CardToolError::board(TOOL, source))?;
        Ok(card_state(key, moved, None))
    }

    pub(crate) async fn run_card_history(
        &self,
        params: CardHistoryParams,
    ) -> Result<CardHistoryOutput, CardToolError> {
        self.card_history_between_reads(params, || async {}).await
    }

    /// [`run_card_history`](Self::run_card_history), with `between` run once
    /// the versions are read and before what the caller sees is read: where a
    /// column turned private, and a version written in it, could otherwise
    /// pass a check older than the row.
    async fn card_history_between_reads<F, Fut>(
        &self,
        params: CardHistoryParams,
        between: F,
    ) -> Result<CardHistoryOutput, CardToolError>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        const TOOL: &str = "hylla_card_history";
        let work_err = |source| CardToolError::work(TOOL, source);
        self.refuse_pinned(TOOL)?;
        let work = self.work_for(TOOL)?;
        let card_key = self.reached(TOOL, Some(&params.card_key))?.to_owned();
        // With no settings.db no column reads as private, so every version
        // would pass the check below and the reply would say none was withheld.
        self.settings_db()
            .map_err(|_| CardToolError::SettingsNotConfigured { tool: TOOL })?;
        let card = self.existing_card(work, TOOL, &card_key).await?;
        let rows = work.history(&card.id).await.map_err(work_err)?;
        // The card and its thread at one write, as `hylla_card_get` reads them.
        let at = work.high_water().await.map_err(work_err)?;
        let thread = work
            .card_thread_head_at(&card.id, at)
            .await
            .map_err(work_err)?;
        between().await;
        // Read after the rows, so no row is judged by a policy older than it.
        let sight = self.sight(TOOL).await?;
        let stored = rows.len();
        // A version's own column decides, by that column's flag now, and the
        // version goes whole: text the person replaced before sending was
        // never sent.
        let versions: Vec<CardVersionDto> = rows
            .into_iter()
            .filter(|v| {
                sight.sees_place(Place::Card {
                    column: v.node.column.as_deref(),
                })
            })
            .map(|v| CardVersionDto {
                version: v.node.uuid.to_string(),
                author: v.node.author.as_str().to_owned(),
                title: v.node.title,
                body: v.node.body,
                column: v.node.column,
                archived: v.node.archived,
                pinned: v.node.pinned,
                kind: v.node.card_kind,
                colour: v.node.colour,
                written_seq: write_number(v.window.snapshot_start),
                replaced_seq: v.window.snapshot_end.map(write_number),
            })
            .collect();
        let board_changes = self
            .board_change_lines(TOOL, work, &thread, &card.id, &sight)
            .await?;
        Ok(CardHistoryOutput {
            card_id: card_key,
            withheld: stored - versions.len(),
            versions,
            board_changes,
        })
    }

    /// The board-change lines on card `id` in `thread`, oldest first, each as
    /// `hylla_board_entry_get` reads it, so a line keeps out what the card's
    /// private era hid. None while the card reads as in a column private to
    /// the person, as `hylla_card_get` then reads no card at all.
    async fn board_change_lines(
        &self,
        tool: &'static str,
        work: &WorkGraph,
        thread: &WorkHead,
        id: &NodeId,
        sight: &Sight,
    ) -> Result<Vec<WorkEntryDto>, CardToolError> {
        let work_err = |source| CardToolError::work(tool, source);
        let ahead = self.decisions_ahead(tool, work, thread).await?;
        let card = thread.node(id).map_err(work_err)?;
        if !sight.sees_place(Place::Card {
            column: ahead.column_of(id, card.column.as_deref()),
        }) {
            return Ok(Vec::new());
        }
        let names = self.names_for_links(tool).await?;
        let shows = shows_in(thread, &ahead, sight);
        let mut lines = Vec::new();
        for on in thread.sources_into(id, WorkEdgeKind::On) {
            let read = thread.version(&on).map_err(work_err)?;
            if read.node.is_board_change() {
                // A line is written once, so the write that opened it is when.
                let written = read.window.snapshot_start;
                let line = entry(thread, names.as_ref(), read.node, &shows).map_err(work_err)?;
                lines.push((written, line));
            }
        }
        lines.sort_by(|(a, la), (b, lb)| a.cmp(b).then_with(|| la.node_id.cmp(&lb.node_id)));
        Ok(lines.into_iter().map(|(_, line)| line).collect())
    }

    pub(crate) async fn run_board_columns(&self) -> Result<BoardColumnsOutput, CardToolError> {
        const TOOL: &str = "hylla_board_columns";
        self.refuse_pinned(TOOL)?;
        let db = self
            .settings_db()
            .map_err(|_| CardToolError::SettingsNotConfigured { tool: TOOL })?;
        let failed = |what| move |source| CardToolError::settings(TOOL, what, source);
        let columns = db
            .vocab_column_list(None)
            .await
            .map_err(failed(READING_COLUMNS))?
            .items;
        let tags = |list: Vec<hylla_settings::BoardTagDecl>| {
            list.into_iter()
                .map(|t| TagDto {
                    name: t.name,
                    label: t.label,
                    colour: t.colour,
                })
                .collect()
        };
        Ok(BoardColumnsOutput {
            columns: columns.into_iter().map(ColumnDto::from).collect(),
            card_kinds: tags(
                db.board_tags(hylla_settings::BoardTags::CardKinds)
                    .await
                    .map_err(failed(READING_CARD_KINDS))?,
            ),
            entry_labels: tags(
                db.board_tags(hylla_settings::BoardTags::EntryLabels)
                    .await
                    .map_err(failed(READING_ENTRY_LABELS))?,
            ),
            colours: db
                .board_colours()
                .await
                .map_err(failed(READING_COLOURS))?
                .into_iter()
                .map(|c| c.name)
                .collect(),
            archived_lane_shown: db
                .board_archived_lane()
                .await
                .map_err(failed(READING_ARCHIVED_LANE))?
                .shown,
            changed_by: "the person, in the app or with `hylla board`; an agent changes a column only with hylla_board_column_change and the person's yes to that exact change, asked with hylla_question_ask"
                .to_owned(),
        })
    }

    /// One change to the person's columns, made only with their yes to it.
    pub(crate) async fn run_board_column_change(
        &self,
        params: BoardColumnChangeParams,
    ) -> Result<BoardColumnChangeOutput, CardToolError> {
        const TOOL: &str = "hylla_board_column_change";
        self.refuse_pinned(TOOL)?;
        let author = self.writer(TOOL, params.author).await?;
        let approved_by = super::search::parse_node_id(params.approved_by);
        let columns = self
            .board_for(TOOL)?
            .change_column_approved(&params.change.into(), &approved_by, &author)
            .await
            .map_err(|source| CardToolError::board(TOOL, source))?;
        Ok(BoardColumnChangeOutput {
            columns: columns.into_iter().map(ColumnDto::from).collect(),
        })
    }

    pub(crate) async fn run_card_archive(
        &self,
        tool: &'static str,
        archived: bool,
        params: CardArchiveParams,
    ) -> Result<CardStateOutput, CardToolError> {
        self.refuse_pinned(tool)?;
        let work = self.work_for(tool)?;
        let mut plan = BoardPlan::default();
        let step = self
            .plan_archive(work, &mut plan, tool, archived, params)
            .await?;
        self.apply_archive(work, step).await
    }

    /// Checks every item before any is written, then writes them in order,
    /// stopping at the first that does not land. Each run item gets its own
    /// audit row, named for the single tool it does the work of.
    pub(crate) async fn run_board_batch(
        &self,
        params: BoardBatchParams,
    ) -> Result<BatchOutput, CardToolError> {
        self.refuse_pinned(BOARD_BATCH)?;
        let work = self.work_for(BOARD_BATCH)?;
        let mut plan = BoardPlan::default();
        // Only an earlier person link could mint an id before an edit's normal planning.
        let mut may_mint = false;
        // Check the whole batch before resolving even the first person link.
        let has_mentions = params.items.iter().any(|item| match item {
            BoardBatchItem::Create { links, .. }
            | BoardBatchItem::Comment { links, .. }
            | BoardBatchItem::Outcome { links, .. }
            | BoardBatchItem::Ask { links, .. }
            | BoardBatchItem::Edit {
                links_add: links, ..
            } => links.iter().any(is_mention),
            _ => false,
        });
        for (index, item) in params.items.iter().enumerate() {
            let (headline, body, links) = match item {
                BoardBatchItem::Create { body, links, .. }
                | BoardBatchItem::Comment { body, links, .. }
                | BoardBatchItem::Outcome { body, links, .. } => (None, body, links),
                BoardBatchItem::Ask {
                    title, body, links, ..
                } => (Some(title.as_str()), body, links),
                BoardBatchItem::Edit {
                    card_key,
                    version,
                    patch,
                    links_add,
                    links_remove,
                    ..
                } => {
                    if may_mint {
                        let tool = item.tool();
                        let check = async {
                            let (_, card, _) =
                                self.board_card(tool, card_key, &params.author).await?;
                            let card = work
                                .as_shown(&card.id, version)
                                .await
                                .map_err(|source| CardToolError::refused_or_work(tool, source))?;
                            Self::patched_text(tool, &card, patch, links_add, links_remove)
                        }
                        .await;
                        check.map_err(|source| CardToolError::BatchItem {
                            batch: BOARD_BATCH,
                            index,
                            source: Box::new(source),
                        })?;
                    }
                    may_mint |= links_add.iter().any(is_mention);
                    continue;
                }
                _ => continue,
            };
            may_mint |= links.iter().any(is_mention);
            if !has_mentions {
                continue;
            }
            check_wire_text(item.tool(), headline, body, links).map_err(|source| {
                CardToolError::BatchItem {
                    batch: BOARD_BATCH,
                    index,
                    source: Box::new(source),
                }
            })?;
        }
        let mut steps = Vec::with_capacity(params.items.len());
        for (index, item) in params.items.into_iter().enumerate() {
            let tool = item.tool();
            let args = serde_json::json!({
                "batch": BOARD_BATCH,
                "batch_index": index,
                "author": params.author,
                "item": item,
            });
            let step = match self.plan_item(work, &mut plan, &params.author, item).await {
                Ok(step) => step,
                Err(source) => {
                    discard_planned(steps.iter().map(|(_, _, step)| step));
                    return Err(CardToolError::BatchItem {
                        batch: BOARD_BATCH,
                        index,
                        source: Box::new(source),
                    });
                }
            };
            steps.push((tool, args, Planned::Board(step)));
        }
        self.run_planned(BOARD_BATCH, work, &mut plan, steps).await
    }

    /// The pinned agent's writes onto its own card, checked whole first.
    pub(crate) async fn run_card_batch(
        &self,
        params: CardBatchParams,
    ) -> Result<BatchOutput, CardToolError> {
        let work = self.work_for(CARD_BATCH)?;
        self.check_card_pin(CARD_BATCH, &params.card_id, Some(&params.agent_id))?;
        let card = self
            .existing_card(work, CARD_BATCH, &params.card_id)
            .await?;
        let mut steps = Vec::with_capacity(params.items.len());
        for (index, item) in params.items.iter().enumerate() {
            let (tool, _, body, links) = item.parts();
            check_wire_text(tool, None, body, links).map_err(|source| {
                CardToolError::BatchItem {
                    batch: CARD_BATCH,
                    index,
                    source: Box::new(source),
                }
            })?;
        }
        let CardBatchParams {
            card_id,
            agent_id,
            items,
        } = params;
        for (index, item) in items.into_iter().enumerate() {
            let args = serde_json::json!({
                "batch": CARD_BATCH,
                "batch_index": index,
                "card_id": card_id,
                "agent_id": agent_id,
                "item": item,
            });
            let (tool, kind, body, links) = item.parts();
            let checked = self
                .plan_card_item(
                    work,
                    &card,
                    (&card_id, &agent_id),
                    tool,
                    kind,
                    body,
                    links.to_vec(),
                )
                .await;
            let note = match checked {
                Ok(note) => note,
                Err(source) => {
                    discard_planned(steps.iter().map(|(_, _, step)| step));
                    return Err(CardToolError::BatchItem {
                        batch: CARD_BATCH,
                        index,
                        source: Box::new(source),
                    });
                }
            };
            steps.push((tool, args, Planned::Note(note)));
        }
        let mut plan = BoardPlan::default();
        self.run_planned(CARD_BATCH, work, &mut plan, steps).await
    }

    /// Checks one item of the pinned agent's batch on `card`, keyed `card_key` and written by
    /// `agent_id`, as its single tool would, its links resolved last so a refusal in its checks
    /// never left a copy.
    #[allow(clippy::too_many_arguments)]
    async fn plan_card_item(
        &self,
        work: &WorkGraph,
        card: &WorkNode,
        (card_key, agent_id): (&str, &str),
        tool: &'static str,
        kind: WorkNodeKind,
        body: &str,
        links: Vec<LinkWire>,
    ) -> Result<NoteStep, CardToolError> {
        if body.trim().is_empty() {
            return Err(CardToolError::refused_or_work(
                tool,
                WorkError::EmptyBody { field: "body" },
            ));
        }
        let author = self.writer(tool, agent_id).await?;
        let mut note = NoteStep {
            tool,
            kind,
            card_key: card_key.to_owned(),
            card: card.id.clone(),
            card_name: card.title.clone().unwrap_or_else(|| card_key.to_owned()),
            author,
            body: body.to_owned(),
            archived: card.archived,
            escalate: false,
            label: None,
            label_words: None,
            notify: None,
            to: Vec::new(),
            not_held: None,
            links: WireLinks::default(),
        };
        if note.notifies() {
            self.notify_for(tool)?;
        }
        note.links = self.wire_links(tool, work, Some(&card.id), links).await?;
        Ok(note)
    }

    /// Writes checked steps in order, each under its own audit row, and
    /// reports every item's outcome. The first item that does not land stops
    /// the batch, and the error lists exactly which items landed.
    async fn run_planned(
        &self,
        batch: &'static str,
        work: &WorkGraph,
        plan: &mut BoardPlan,
        steps: Vec<(&'static str, serde_json::Value, Planned)>,
    ) -> Result<BatchOutput, CardToolError> {
        // Non-mention targets have now passed their own checks. Keep their
        // typed refusals, but refuse mismatches before the first audit/write.
        for (index, (tool, _, step)) in steps.iter().enumerate() {
            let (headline, body, links) = match step {
                Planned::Board(BoardStep::Create(s)) => (None, &s.new.body, &s.links),
                Planned::Board(BoardStep::Ask(s)) => {
                    (Some(s.question.title.as_str()), &s.question.body, &s.links)
                }
                Planned::Board(BoardStep::Note(s)) | Planned::Note(s) => (None, &s.body, &s.links),
                _ => continue,
            };
            if let Err(error) = hylla_work::check_link_text(
                headline,
                body,
                links.links.links.iter().map(|l| l.key.as_str()),
            ) {
                discard_planned(steps.iter().map(|(_, _, step)| step));
                return Err(CardToolError::BatchItem {
                    batch,
                    index,
                    source: Box::new(CardToolError::refused_or_work(tool, WorkError::Link(error))),
                });
            }
        }
        let audit = self.item_audit(batch)?;
        let mut items = Vec::with_capacity(steps.len());
        let mut stopped: Option<String> = None;
        for (index, (tool, args, step)) in steps.into_iter().enumerate() {
            if stopped.is_some() {
                step.discard_links();
                items.push(BatchItemOutcome {
                    index,
                    tool: tool.to_owned(),
                    status: BatchItemStatus::NotAttempted,
                    result: None,
                    error: None,
                });
                continue;
            }
            let pending = match &audit {
                Some(audit) => match audit.start(tool, &args).await {
                    Ok(seq) => Some(seq),
                    Err(detail) => {
                        step.discard_links();
                        let err = CardToolError::AuditWrite { tool, detail };
                        stopped = Some(format!("item {index}: {err}"));
                        items.push(failed_outcome(index, tool, BatchItemStatus::Failed, &err));
                        continue;
                    }
                },
                None => None,
            };
            let outcome = match self.apply_planned(work, plan, step).await {
                Ok(result) => BatchItemOutcome {
                    index,
                    tool: tool.to_owned(),
                    status: BatchItemStatus::Landed,
                    result: Some(result),
                    error: None,
                },
                Err(err) => {
                    // The card landed before its question failed.
                    let status = if matches!(
                        err,
                        CardToolError::NeedsYouNotRaised { .. }
                            | CardToolError::NeedsYouRowUnreadable { .. }
                    ) {
                        BatchItemStatus::Partial
                    } else {
                        BatchItemStatus::Failed
                    };
                    stopped = Some(format!("item {index}: {err}"));
                    failed_outcome(index, tool, status, &err)
                }
            };
            if let (Some(audit), Some(seq)) = (&audit, pending)
                && let Err(detail) = audit.finish(seq, &outcome).await
            {
                let err = CardToolError::AuditWrite { tool, detail };
                stopped.get_or_insert_with(|| format!("item {index}: {err}"));
            }
            items.push(outcome);
        }
        match stopped {
            None => Ok(BatchOutput { items }),
            Some(reason) => Err(CardToolError::BatchIncomplete {
                batch,
                reason,
                landed: landed_summary(&items),
                items,
            }),
        }
    }

    async fn apply_planned(
        &self,
        work: &WorkGraph,
        plan: &mut BoardPlan,
        step: Planned,
    ) -> Result<BatchItemResult, CardToolError> {
        match step {
            Planned::Board(step) => self.apply_step(work, plan, step).await,
            Planned::Note(note) => self
                .write_note(work, note)
                .await
                .map(BatchItemResult::Written),
        }
    }

    /// The audit run a batch writes its per-item rows into; `None` when no
    /// audit.db is wired, as for every other call on such a serve.
    fn item_audit(&self, batch: &'static str) -> Result<Option<ItemAudit>, CardToolError> {
        let Some(audit) = self.audit.clone() else {
            return Ok(None);
        };
        let run_id = self
            .live_run
            .get()
            .cloned()
            .ok_or_else(|| CardToolError::AuditWrite {
                tool: batch,
                detail: "no live audit run is open for this serve".to_owned(),
            })?;
        Ok(Some(ItemAudit { audit, run_id }))
    }

    /// One comment, question or outcome on a card. A comment someone other
    /// than the developer wrote is pushed to him as a question is, unless its
    /// card is archived.
    async fn write_note(
        &self,
        work: &WorkGraph,
        mut note: NoteStep,
    ) -> Result<CardWriteOutput, CardToolError> {
        let links = std::mem::take(&mut note.links);
        let news = note.is_news();
        // Resolved before the write, so no comment lands that could not say
        // whether it reached him.
        let notify = if note.notifies() {
            match self.notify_for(note.tool) {
                Ok(notify) => Some(notify),
                Err(e) => {
                    links.discard();
                    return Err(e);
                }
            }
        } else {
            None
        };
        let not_held = note.not_held.take();
        let key = uuid::Uuid::new_v4().to_string();
        let meta = note.meta();
        let push_title = note.push_title();
        let elsewhere = note.reaches() && !note.notifies();
        let new = NewWorkNode {
            kind: note.kind,
            key: key.clone(),
            author: note.author,
            body: note.body,
            to: note.to,
        };
        let copies = links.copies;
        let written = match (note.escalate, links.links) {
            (true, links) if !links.links.is_empty() => work
                .escalate_with_links(new, &note.card, meta, links)
                .await
                .map(|(node, _)| node),
            (true, _) => work.escalate_entry(new, note.card, meta).await,
            (false, links) if !links.links.is_empty() => work
                .entry_with_links(new, &note.card, Vec::new(), meta, links)
                .await
                .map(|(node, _)| node),
            (false, _) => {
                work.create_entry(new, &[(WorkEdgeKind::On, note.card)], meta)
                    .await
            }
        };
        let node = written.map_err(|source| {
            remove_link_copies(&copies);
            CardToolError::refused_or_work(note.tool, source)
        })?;
        let pushed = match notify {
            Some(notify) => Some(
                self.push_if_wanted(
                    notify,
                    BoardPush {
                        heading: hylla_notify::NotifyHeading::Comment,
                        title: push_title.as_str().into(),
                        opens: &node.id,
                    },
                )
                .await,
            ),
            // News that tells nobody says why.
            None if elsewhere => Some(ELSEWHERE),
            None if news => Some(NotifyOutcome {
                status: NotifyStatus::Archived,
                error: None,
            }),
            None => None,
        };
        Ok(CardWriteOutput {
            node_id: node.id.to_string(),
            key,
            kind: note.kind.as_str().to_owned(),
            card_id: note.card_key,
            author: node.author.as_str().to_owned(),
            notify: pushed,
            needs_you: None,
            not_held,
        })
    }

    pub(crate) async fn run_archive_purge(
        &self,
        params: ArchivePurgeParams,
    ) -> Result<ArchivePurgeOutput, CardToolError> {
        const TOOL: &str = "hylla_board_purge_archived";
        self.refuse_pinned(TOOL)?;
        self.board_caller(TOOL)?;
        let work = self.work_for(TOOL)?;
        let refuse = |reason: String| CardToolError::PurgeRefused { tool: TOOL, reason };
        let settings = self
            .settings
            .as_ref()
            .ok_or(CardToolError::SettingsNotConfigured { tool: TOOL })?;
        let private_columns = hylla_work::board_columns(settings)
            .await
            .map_err(|source| CardToolError::settings(TOOL, "reading board columns", source))?
            .private();
        let policy = hylla_work::ArchivePurgePolicy::new(params.keep_authors, params.keep_keys)
            .and_then(|policy| policy.with_commenters(params.keep_commenters))
            .map_err(|error| refuse(error.to_string()))?;
        let declaration = settings
            .archive_purge_declaration()
            .await
            .map_err(|source| {
                CardToolError::settings(TOOL, "reading the archive purge declaration", source)
            })?
            .ok_or_else(|| {
                refuse("missing board.archive_purge declaration; nothing was deleted".into())
            })?;
        let policy = policy
            .with_declaration(declaration)
            .with_private_columns(private_columns);
        let plan = work
            .plan_archive_purge(&policy)
            .await
            .map_err(|source| CardToolError::refused_or_work(TOOL, source))?;
        for key in plan
            .delete_keys
            .iter()
            .chain(plan.kept.iter().map(|card| &card.key))
        {
            self.reached(TOOL, Some(key))?;
        }
        if params.dry_run {
            return Ok(ArchivePurgeOutput {
                dry_run: true,
                plan: serde_json::json!(plan),
                closed: None,
                cleanup: None,
                cleanup_error: None,
            });
        }
        if params.expected_selection.as_deref() != Some(plan.selection_hash.as_str()) {
            return Err(refuse(
                "reviewed selection is missing or changed; run dry-run again; nothing was deleted"
                    .into(),
            ));
        }
        let settings = self
            .settings
            .as_ref()
            .ok_or(CardToolError::SettingsNotConfigured { tool: TOOL })?;
        if !std::path::Path::new(&params.project).is_absolute() {
            return Err(refuse(
                "cleanup project must be absolute; nothing was deleted".into(),
            ));
        }
        hylla_work::new_file::declared_attachment_folders(settings, &params.project)
            .await
            .map_err(|source| {
                CardToolError::settings(TOOL, "reading declared attachment folders", source)
            })?;
        let closed = work
            .execute_archive_purge(&plan)
            .await
            .map_err(|source| CardToolError::refused_or_work(TOOL, source))?;
        let cleanup = work
            .cleanup_purged_attachments(settings, std::path::Path::new(&params.project))
            .await;
        let (cleanup, cleanup_error) = match cleanup {
            Ok(cleanup) => (Some(serde_json::json!(cleanup)), None),
            Err(error) => (None, Some(error.to_string())),
        };
        Ok(ArchivePurgeOutput {
            dry_run: false,
            plan: serde_json::json!(plan),
            closed: Some(serde_json::json!(closed)),
            cleanup,
            cleanup_error,
        })
    }

    pub(crate) async fn run_card_delete(
        &self,
        params: CardDeleteParams,
    ) -> Result<CardDeleteOutput, CardToolError> {
        const TOOL: &str = "hylla_card_delete";
        self.refuse_pinned(TOOL)?;
        let work = self.work_for(TOOL)?;
        let refuse = |source| CardToolError::refused_or_work(TOOL, source);
        let card_key = self.reached(TOOL, Some(&params.card_key))?.to_owned();
        let card = self.existing_card(work, TOOL, &card_key).await?;
        // The delete is anchored on the version the caller read, not the one
        // there now, so a card changed since drifts instead of going unread.
        let card = work
            .as_shown(&card.id, &params.version)
            .await
            .map_err(refuse)?;
        let mut shown = std::collections::BTreeSet::new();
        for id in params.thread {
            if !shown.insert(super::search::parse_node_id(id)) {
                return Err(refuse(WorkError::RepeatedThreadEntry));
            }
        }
        // The delete stands once it lands, so a failure of the queue's step after it
        // is said beside it rather than reported as a failure of the delete.
        let deletion = match self.settings_db() {
            Ok(settings) => Board::new(work, settings)
                .delete_card_seen(&card, &shown)
                .await
                .map(|done| (done.deleted, done.queue_push_failed)),
            Err(_) => work
                .delete_card_seen(&card, &shown)
                .await
                .map(|deleted| (deleted, None)),
        };
        let (deleted, queue_push_failed) = match deletion {
            Ok(deletion) => deletion,
            // The refusal stands, as a delete must not break a private link, but
            // it names only what the caller may see.
            Err(WorkError::StillReferenced { node, by }) => {
                let unseen = self.unseen_of(work, TOOL, &by).await?;
                return Err(refuse(WorkError::StillReferenced {
                    node,
                    by: by.into_iter().filter(|id| !unseen.contains(id)).collect(),
                }));
            }
            Err(other) => return Err(refuse(other)),
        };
        Ok(CardDeleteOutput {
            card_id: card_key,
            node_id: deleted.card.to_string(),
            nodes_closed: deleted.nodes.iter().map(ToString::to_string).collect(),
            edges_closed: deleted.edges_closed,
            closed_at: deleted.closed_at.value(),
            assignments_left: deleted
                .assignments_left
                .iter()
                .map(ToString::to_string)
                .collect(),
            duties_ended: deleted
                .duties_ended
                .iter()
                .map(ToString::to_string)
                .collect(),
            queue_push_failed,
        })
    }

    /// Records that this serve's channel author read one item addressed to it,
    /// so no later session is offered it again.
    pub(crate) async fn run_card_ack_batch(
        &self,
        params: CardAckBatchParams,
    ) -> Result<Vec<CardAckOutput>, CardToolError> {
        const TOOL: &str = "hylla_card_ack_batch";
        let recipient = self
            .board_channel
            .as_ref()
            .ok_or(CardToolError::BoardChannelOff { tool: TOOL })?
            .author();
        let mut validated = Vec::new();
        for item in params.items {
            let item = self.validate_ack(TOOL, item).await?;
            if !validated.iter().any(|(_, id)| id == &item.1) {
                validated.push(item);
            }
        }
        let ids: Vec<_> = validated.iter().map(|(_, id)| id.clone()).collect();
        let names = self.names_of(TOOL, recipient).await?;
        let receipts = self
            .work_for(TOOL)?
            .record_received(&ids, recipient, &names)
            .await
            .map_err(|source| CardToolError::refused_or_work(TOOL, source))?;
        validated
            .into_iter()
            .zip(receipts)
            .map(|((card_id, item), receipt)| {
                Ok(CardAckOutput {
                    card_id,
                    item_id: item.to_string(),
                    recipient: recipient.as_str().to_owned(),
                    receipt_id: receipt.id.to_string(),
                    at: receipt.at,
                    written: receipt.written,
                })
            })
            .collect()
    }

    pub(crate) async fn run_board_pending(
        &self,
        params: BoardPendingParams,
    ) -> Result<BoardPendingOutput, CardToolError> {
        const TOOL: &str = "hylla_board_pending";
        if params.limit == Some(0) {
            return Err(CardToolError::ZeroLimit { tool: TOOL });
        }
        let channel = self
            .board_channel
            .as_ref()
            .ok_or(CardToolError::BoardChannelOff { tool: TOOL })?;
        // The candidates are chosen by these names; each batch reads them
        // again inside its token window and refuses if they moved.
        let names = self.names_of(TOOL, channel.author()).await?;
        let work = self.work_for(TOOL)?;
        let started = std::time::Instant::now();
        let at = work
            .high_water()
            .await
            .map_err(|source| CardToolError::work(TOOL, source))?;
        let high_water_us = started.elapsed().as_micros();
        let read_timing_before = work.reader_timing();
        let projection_started = std::time::Instant::now();
        let (ids, addressed, validation, receipts, stages, receipt_counts) = work
            .recipient_ids_timed_at(&names, at)
            .await
            .map_err(|source| CardToolError::work(TOOL, source))?;
        let projection_us = projection_started.elapsed().as_micros();
        let candidate_count = ids.len();
        let hydration_started = std::time::Instant::now();
        let mut batches = 0_usize;
        let mut selected_count = 0_usize;
        let mut candidates = ids
            .into_iter()
            .filter(|id| {
                params
                    .cursor
                    .as_ref()
                    .is_none_or(|cursor| id.as_str() > cursor.as_str())
            })
            .peekable();
        let mut items = Vec::new();
        let target = params.limit.map(|limit| limit as usize + 1);
        let mut eligibility: std::collections::BTreeMap<NodeId, bool> = Default::default();
        let mut eligibility_settings = None;
        while candidates.peek().is_some() && target.is_none_or(|target| items.len() < target) {
            let take = target.map_or(256, |target| target - items.len());
            let batch: Vec<_> = candidates.by_ref().take(take).collect();
            batches += 1;
            selected_count += batch.len();
            let selected: std::collections::HashSet<_> = batch.iter().cloned().collect();
            let mut head = work
                .recipient_items_head_at(batch, at)
                .await
                .map_err(|source| CardToolError::work(TOOL, source))?;
            // Only the rows a delivery decision reads count, so a session's
            // heartbeat or another session binding its name never refuses.
            let settings_before = match &self.settings {
                Some(settings) => {
                    Some(settings.board_delivery_token().await.map_err(|source| {
                        CardToolError::settings(TOOL, "reading delivery settings revision", source)
                    })?)
                }
                None => None,
            };
            if self.names_of(TOOL, channel.author()).await? != names {
                return Err(CardToolError::DeliverySettingsChanged);
            }
            let private = match &self.settings {
                Some(settings) => hylla_work::board_columns(settings)
                    .await
                    .map_err(|source| CardToolError::settings(TOOL, READING_COLUMNS, source))?
                    .private(),
                None => Default::default(),
            };
            let decided = match &self.settings {
                Some(settings) => {
                    let sent = Default::default();
                    let scan = (channel, names.as_slice(), &sent);
                    crate::board_channel::decisions_a_scan_needs(work, &head, scan, settings)
                        .await
                        .map_err(|source| CardToolError::work(TOOL, source))?
                }
                None => DecisionsAhead::default(),
            };
            let policy = match &self.settings {
                Some(settings) => {
                    Some(settings.require_board_delivery().await.map_err(|source| {
                        CardToolError::settings(TOOL, "reading board delivery exclusions", source)
                    })?)
                }
                None => None,
            };
            if eligibility_settings != settings_before {
                eligibility.clear();
            }
            let events = crate::board_channel::due_events(
                &mut head,
                channel,
                &names,
                &Default::default(),
                &private,
                &decided,
            )
            .await
            .map_err(|source| CardToolError::work(TOOL, source))?;
            let events = crate::board_channel::declared_due_events(
                work,
                &head,
                events,
                &decided,
                policy.as_ref(),
                &mut eligibility,
            )
            .await
            .map_err(|source| CardToolError::work(TOOL, source))?;
            let settings_after = match &self.settings {
                Some(settings) => {
                    Some(settings.board_delivery_token().await.map_err(|source| {
                        CardToolError::settings(TOOL, "reading delivery settings revision", source)
                    })?)
                }
                None => None,
            };
            if settings_after == settings_before {
                eligibility_settings = settings_before;
            } else {
                return Err(CardToolError::DeliverySettingsChanged);
            }
            items.extend(
                events
                    .into_iter()
                    .filter(|event| selected.contains(&event.item))
                    .map(|event| BoardPendingItem {
                        card_id: event.meta["card_id"].clone(),
                        item_id: event.item.to_string(),
                        delivered: event.replay,
                        received: false,
                    }),
            );
        }
        let timing = read_timing_before
            .zip(work.reader_timing())
            .map(|(before, after)| card_read_timing_delta(before, after));
        tracing::info!(
            high_water_us,
            projection_us,
            addressed_us = addressed.as_micros(),
            validation_us = validation.as_micros(),
            receipts_us = receipts.as_micros(),
            receipt_edges_us = stages[0].as_micros(),
            receipt_nodes_us = stages[1].as_micros(),
            receipt_decode_us = stages[2].as_micros(),
            receipt_edges = receipt_counts[0],
            receipt_nodes = receipt_counts[1],
            reader_timing = ?timing,
            hydration_us = hydration_started.elapsed().as_micros(),
            elapsed_us = started.elapsed().as_micros(),
            candidate_count,
            selected_count,
            batches,
            eligible = items.len(),
            "board pending read"
        );
        items.sort_by(|a, b| a.item_id.cmp(&b.item_id));
        let total = (candidates.peek().is_none() && params.cursor.is_none()).then_some(items.len());
        let truncated = params
            .limit
            .is_some_and(|limit| items.len() > limit as usize);
        if let Some(limit) = params.limit {
            items.truncate(limit as usize);
        }
        let next_cursor = if truncated {
            items.last().map(|item| item.item_id.clone())
        } else {
            None
        };
        let receipt_projection_warning = match work.receipt_projection_status().await {
            Ok(true) => None,
            Ok(false) => {
                Some("receipt projection not ready: source changed during validation".into())
            }
            Err(WorkError::Storage(
                hylla_storage::StorageError::WorkReceiptProjectionUnsupported,
            )) => Some(
                "receipt projection not ready: storage adapter does not support validated routing"
                    .into(),
            ),
            Err(error @ WorkError::Corrupt { .. }) => {
                tracing::error!(tool = TOOL, error = %error, "{BOARD_DATA_FAILED}");
                Some(format!("receipt projection not ready: {BOARD_DATA_FAILED}"))
            }
            Err(source) => return Err(CardToolError::work(TOOL, source)),
        };
        Ok(BoardPendingOutput {
            receipt_projection_warning,
            items,
            total,
            truncated,
            next_cursor,
        })
    }

    pub(crate) async fn run_card_ack(
        &self,
        params: CardAckParams,
    ) -> Result<CardAckOutput, CardToolError> {
        const TOOL: &str = "hylla_card_ack";
        let (card_key, id) = self.validate_ack(TOOL, params).await?;
        self.write_ack(self.work_for(TOOL)?, card_key, &id).await
    }

    /// Records that this serve's channel author read the item `id` on the card keyed
    /// `card_key`, once [`validate_ack_item`](Self::validate_ack_item) has checked it.
    async fn write_ack(
        &self,
        work: &WorkGraph,
        card_key: String,
        id: &NodeId,
    ) -> Result<CardAckOutput, CardToolError> {
        const TOOL: &str = "hylla_card_ack";
        let recipient = self
            .board_channel
            .as_ref()
            .ok_or(CardToolError::BoardChannelOff { tool: TOOL })?
            .author();
        let names = self.names_of(TOOL, recipient).await?;
        let receipt = work
            .record_received(std::slice::from_ref(id), recipient, &names)
            .await
            .map_err(|source| CardToolError::refused_or_work(TOOL, source))?
            .remove(0);
        Ok(CardAckOutput {
            card_id: card_key,
            item_id: id.to_string(),
            recipient: recipient.as_str().to_owned(),
            receipt_id: receipt.id.to_string(),
            at: receipt.at,
            written: receipt.written,
        })
    }

    async fn validate_ack(
        &self,
        tool: &'static str,
        params: CardAckParams,
    ) -> Result<(String, hylla_model::NodeId), CardToolError> {
        let (card_key, item) = self.validate_ack_item(tool, params).await?;
        Ok((card_key, item.id))
    }

    async fn validate_ack_item(
        &self,
        tool: &'static str,
        params: CardAckParams,
    ) -> Result<(String, WorkNode), CardToolError> {
        const TOOL: &str = "hylla_card_ack";
        check_card_key(tool, "card_key", &params.card_key)?;
        let channel = self
            .board_channel
            .as_ref()
            .ok_or(CardToolError::BoardChannelOff { tool: TOOL })?;
        let card_key = self.reached(TOOL, Some(&params.card_key))?.to_owned();
        let work = self.work_for(TOOL)?;
        let card = self.existing_card(work, TOOL, &card_key).await?;
        let not_on_card = || CardToolError::ItemNotOnCard {
            tool: TOOL,
            item_id: params.item_id.clone(),
            card_id: card_key.clone(),
        };
        let id = super::search::parse_node_id(params.item_id.clone());
        let item = match work.node(&id).await {
            Ok(node) if node.kind.is_item() => node,
            Ok(_) | Err(WorkError::Storage(hylla_storage::StorageError::NodeNotFound { .. })) => {
                return Err(not_on_card());
            }
            Err(source) => return Err(CardToolError::work(TOOL, source)),
        };
        if !work
            .hangs_on(&item, &card.id)
            .await
            .map_err(|source| CardToolError::work(TOOL, source))?
        {
            return Err(not_on_card());
        }
        let recipient = channel.author();
        let names = self.names_of(TOOL, recipient).await?;
        if !item.to.iter().any(|to| names.contains(to)) {
            return Err(CardToolError::NotAddressed {
                tool: TOOL,
                item_id: params.item_id,
                recipient: recipient.as_str().to_owned(),
            });
        }
        Ok((card_key, item))
    }

    /// Every name `who` goes by on the board: an item addressed to an older
    /// name of this session is its own too.
    async fn names_of(
        &self,
        tool: &'static str,
        who: &Author,
    ) -> Result<Vec<String>, CardToolError> {
        match &self.settings {
            Some(settings) => settings
                .board_names()
                .await
                .map(|names| names.all_names_of(who.as_str()))
                .map_err(|source| CardToolError::settings(tool, READING_NAMES, source)),
            None => Ok(vec![who.as_str().to_owned()]),
        }
    }

    pub(crate) async fn run_card_attach(
        &self,
        params: CardAttachParams,
    ) -> Result<CardAttachOutput, CardToolError> {
        const TOOL: &str = "hylla_card_attach";
        self.refuse_pinned(TOOL)?;
        let work = self.work_for(TOOL)?;
        let mut plan = BoardPlan::default();
        let step = self
            .plan_attach(
                work,
                &mut plan,
                &params.author,
                params.card_key,
                params.target_id,
                params.paths,
            )
            .await?;
        Self::apply_attach(work, step).await
    }

    fn notify_for(&self, tool: &'static str) -> Result<&hylla_config::NotifyConfig, CardToolError> {
        self.notify()
            .ok_or(CardToolError::NotifyNotConfigured { tool })
    }

    /// Pushes `push` unless the developer's declared notices turn phone
    /// questions off; a comment rides the same choice, as it rides the same
    /// alert. Read per push, so a change in the app applies to the next one. A
    /// serve holding no `settings.db` has no such choice and pushes as its
    /// sink declares.
    async fn push_if_wanted(
        &self,
        notify: &hylla_config::NotifyConfig,
        push: BoardPush<'_>,
    ) -> NotifyOutcome {
        if let Some(settings) = self.settings.as_ref() {
            match settings.notices().await {
                Ok(Some(notices)) if !notices.phone.question => {
                    return NotifyOutcome {
                        status: NotifyStatus::Off,
                        error: None,
                    };
                }
                Ok(Some(_)) => {}
                Ok(None) => {
                    return NotifyOutcome {
                        status: NotifyStatus::Failed,
                        error: Some(format!(
                            "the `{}` setting is missing, so nothing was sent; set Notices again in the app's Settings",
                            hylla_settings::NOTICES_KEY
                        )),
                    };
                }
                Err(e) => {
                    return NotifyOutcome {
                        status: NotifyStatus::Failed,
                        error: Some(e.to_string()),
                    };
                }
            }
        }
        push_board(
            self.apns(),
            notify,
            self.settings.as_ref(),
            self.question_link(),
            push,
        )
        .await
    }

    /// Pushes `question` as [`push_if_wanted`](Self::push_if_wanted) does and,
    /// once the sink accepted it, records that on the board: only a question
    /// the person was told about covers its terminal's wait, so the desktop
    /// skips that wait's own push without telling them nothing. A record that
    /// cannot be written leaves the push sent and says so; the desktop then
    /// pushes the wait too, which repeats news rather than drops it.
    pub(crate) async fn push_question(
        &self,
        work: &WorkGraph,
        notify: &hylla_config::NotifyConfig,
        question: &WorkNode,
    ) -> NotifyOutcome {
        let mut pushed = self
            .push_if_wanted(notify, BoardPush::question(question))
            .await;
        if pushed.status == NotifyStatus::Sent {
            let recorded = match Author::named(hylla_work::DEVELOPER) {
                Ok(person) => work
                    .record_receipt(&question.id, &person, hylla_work::ReceiptStage::Pushed)
                    .await
                    .map(|_| ()),
                Err(e) => Err(e),
            };
            if let Err(e) = recorded {
                tracing::warn!(question = %question.id, "push sent but not recorded: {e}");
                log_raw_cas_refusal("the push of a question", &e);
                pushed.error = Some(format!(
                    "sent, but the board could not record it ({}), so this terminal's own wait will be pushed too",
                    ToAgent(&e)
                ));
            }
        }
        pushed
    }

    pub(crate) async fn run_question_ask(
        &self,
        params: QuestionAskParams,
    ) -> Result<CardWriteOutput, CardToolError> {
        const TOOL: &str = "hylla_question_ask";
        self.refuse_pinned(TOOL)?;
        let work = self.work_for(TOOL)?;
        let mut plan = BoardPlan::default();
        let mut step = self
            .plan_ask(
                work,
                &mut plan,
                &params.author,
                params.card_id,
                params.title,
                params.body,
                params.refs,
                params.work_refs,
                params.to,
            )
            .await?;
        // Probed before any write, so a bad path refuses with nothing written.
        step.files = self.probe_files(TOOL, params.attachments).await?;
        let card = work
            .id_for(WorkNodeKind::Card, &step.card_key)
            .map_err(|source| CardToolError::refused_or_work(TOOL, source))?;
        if params.links.iter().any(is_mention) {
            check_wire_text(
                TOOL,
                Some(&step.question.title),
                &step.question.body,
                &params.links,
            )?;
        }
        step.links = self
            .wire_links(TOOL, work, Some(&card), params.links)
            .await?;
        self.apply_ask(work, step).await
    }

    /// The id and key of the card `question` hangs on. Every question is written
    /// with an `on` edge, so one without is corrupt rather than cardless.
    async fn question_card(
        work: &WorkGraph,
        tool: &'static str,
        question: &WorkNode,
    ) -> Result<(NodeId, String), CardToolError> {
        let work_err = |source| CardToolError::work(tool, source);
        let card = work
            .edges_from(&question.id)
            .await
            .map_err(work_err)?
            .into_iter()
            .find(|e| e.kind == WorkEdgeKind::On)
            .ok_or_else(|| {
                work_err(WorkError::Corrupt {
                    id: question.id.clone(),
                    reason: "question hangs on no card".to_owned(),
                })
            })?
            .to;
        let key = work.key_of(&card).await.map_err(work_err)?;
        Ok((card, key))
    }

    pub(crate) async fn run_question_answer(
        &self,
        params: QuestionAnswerParams,
    ) -> Result<ReplyOutput, CardToolError> {
        const TOOL: &str = "hylla_question_answer";
        self.refuse_pinned(TOOL)?;
        let work = self.work_for(TOOL)?;
        let refuse = |source| CardToolError::refused_or_work(TOOL, source);
        let author = self.writer(TOOL, params.author).await?;
        let not_found = || CardToolError::QuestionNotFound {
            tool: TOOL,
            question_id: params.question_id.clone(),
        };
        let id = super::search::parse_node_id(params.question_id.clone());
        let question = match work.node(&id).await {
            Ok(node) if node.kind == WorkNodeKind::Question => node,
            Ok(_) | Err(WorkError::Storage(hylla_storage::StorageError::NodeNotFound { .. })) => {
                return Err(not_found());
            }
            Err(source) => return Err(CardToolError::work(TOOL, source)),
        };
        // A reply is a write on the card the question hangs on, so the caller
        // must reach that card. A false below is the pin's own refusal, in the
        // words `reach` gives it.
        let (on, card_key) = Self::question_card(work, TOOL, &question).await?;
        if !reaches_stored(TOOL, self.board_caller(TOOL)?, &on, &card_key)? {
            self.reached(TOOL, Some(&card_key))?;
        }
        let limits = self.limits_for(TOOL)?;
        // An answer and a follow-up alike go to whoever asked: a reply, never
        // refused because the asker is not running now.
        let Reached {
            to: asker,
            not_held,
        } = self.reply_to(TOOL, question.author.as_str()).await;
        if params.links.iter().any(is_mention) {
            check_wire_text(
                TOOL,
                params.follow_up.as_ref().map(|q| q.title.as_str()),
                &params.body,
                &params.links,
            )?;
        }
        let (reply, pushed, queue_push_failed) = match params.follow_up {
            None => {
                limits.check_body("answer", &params.body).map_err(refuse)?;
                let links = self
                    .question_links(TOOL, work, &card_key, params.links)
                    .await?;
                let answer = work
                    .answer_with_links(&question, author.clone(), params.body, asker, links.links)
                    .await
                    .map_err(|source| {
                        remove_link_copies(&links.copies);
                        refuse(source)
                    })?;
                // The answer has landed, so a failed push says so rather than
                // reporting a failure of the answer.
                let failed = match self.settings_db() {
                    Ok(settings) => Board::new(work, settings)
                        .release(&question.id, &author)
                        .await
                        .err()
                        .map(|e| e.to_string()),
                    Err(_) => None,
                };
                (answer, None, failed)
            }
            Some(follow_up) => {
                let notify = self.notify_for(TOOL)?;
                let refs = parse_refs(follow_up.refs).map_err(refuse)?;
                let related = parse_work_refs(follow_up.work_refs);
                self.check_refs(work, TOOL, &related, &[]).await?;
                let links = self
                    .question_links(TOOL, work, &card_key, params.links)
                    .await?;
                let asked = work
                    .follow_up_with_links(
                        &question.id,
                        NewQuestion {
                            key: uuid::Uuid::new_v4().to_string(),
                            author,
                            title: follow_up.title,
                            body: params.body,
                            refs,
                            to: asker,
                            terminal: self.terminal_identity().map(str::to_owned),
                        },
                        limits,
                        &related,
                        links.links,
                    )
                    .await
                    .map_err(|source| {
                        remove_link_copies(&links.copies);
                        refuse(source)
                    })?;
                let pushed = self.push_question(work, notify, &asked).await;
                (asked, Some(pushed), None)
            }
        };
        Ok(ReplyOutput {
            node_id: reply.id.to_string(),
            kind: reply.kind.as_str().to_owned(),
            question_id: params.question_id,
            author: reply.author.as_str().to_owned(),
            notify: pushed,
            queue_push_failed,
            not_held,
        })
    }
}

/// Only a board card reaches here: the work graph refuses a run's card, the
/// one kind with no column of its own.
fn card_state(
    card_id: String,
    card: WorkNode,
    needs_you: Option<NeedsYouOutput>,
) -> CardStateOutput {
    CardStateOutput {
        card_id,
        node_id: card.id.to_string(),
        column: card.column.unwrap_or_default(),
        archived: card.archived,
        pinned: card.pinned,
        kind: card.card_kind,
        colour: card.colour,
        version: card.uuid.to_string(),
        author: card.author.as_str().to_owned(),
        needs_you,
        queue_push_failed: None,
        not_held: None,
    }
}

impl HyllaServer {
    /// Every named file, sized against the declared limit, then hashed, before
    /// any write, so a bad path refuses the call with nothing written. No
    /// paths needs no limit.
    ///
    /// A file is linked where it lies only inside the project: the one this
    /// server works in, else the one the desktop has open. Any other file is
    /// copied into that project's attachments folder as it lands, so the card
    /// never points outside the project; that folder is checked here too, and
    /// with no project to copy into, the call is refused.
    async fn probe_files(
        &self,
        tool: &'static str,
        paths: Vec<String>,
    ) -> Result<ProbedFiles, CardToolError> {
        if paths.is_empty() {
            return Ok(ProbedFiles::default());
        }
        let db = self
            .settings_db()
            .map_err(|_| CardToolError::SettingsNotConfigured { tool })?;
        let limits = db
            .attachment_limits()
            .await
            .map_err(|source| CardToolError::Settings {
                tool,
                what: READING_ATTACHMENT_LIMITS,
                source: Box::new(source),
            })?
            .ok_or(CardToolError::AttachmentLimitsUndeclared { tool })?;
        let policy = hylla_work::AttachPolicy::new(limits.max_bytes);
        let policy = match self.work_graph() {
            Some(work) => work.attach_policy(policy),
            None => policy,
        };
        let files = hylla_work::probe_all(
            paths.into_iter().map(std::path::PathBuf::from).collect(),
            policy,
        )
        .await
        .map_err(|source| CardToolError::refused_or_work(tool, source))?;
        let work = self
            .work_graph()
            .ok_or(CardToolError::WorkNotConfigured { tool })?;
        let project = self.attach_project(tool, work, db).await?;
        let inside = |file: &hylla_work::AttachmentFile| {
            project
                .as_deref()
                .is_some_and(|root| std::path::Path::new(file.path()).starts_with(root))
        };
        let files: Vec<_> = files
            .into_iter()
            .map(|file| {
                let copy = !inside(&file);
                (file, copy)
            })
            .collect();
        if !files.iter().any(|(_, copy)| *copy) {
            return Ok(ProbedFiles { files, into: None });
        }
        let Some(project) = project else {
            return Err(CardToolError::AttachmentNoProject { tool });
        };
        Ok(ProbedFiles {
            files,
            into: Some((project, db.clone())),
        })
    }

    /// The project files are copied into: the one this server works in, when
    /// a new file there has a folder to go to, else the one the desktop has
    /// open, on the same terms. A folder with no attachments folder, such as
    /// a run's own folder outside any repository, is no such project.
    async fn attach_project(
        &self,
        tool: &'static str,
        work: &WorkGraph,
        settings: &hylla_settings::SettingsDb,
    ) -> Result<Option<String>, CardToolError> {
        let open = settings
            .open_project()
            .await
            .map_err(|source| CardToolError::Settings {
                tool,
                what: READING_OPEN_PROJECT,
                source: Box::new(source),
            })?;
        let candidates = self
            .working_dir()
            .map(std::path::Path::to_path_buf)
            .into_iter()
            .chain(open.map(std::path::PathBuf::from));
        for dir in candidates {
            if let Ok(place) = hylla_work::new_file::attachment_place(work, settings, &dir).await
                && place.folder.is_some()
            {
                return Ok(Some(place.project));
            }
        }
        Ok(None)
    }
}

/// Files checked for an attach, each with whether it is copied into the
/// project as it lands rather than linked where it lies.
#[derive(Default)]
struct ProbedFiles {
    files: Vec<(hylla_work::AttachmentFile, bool)>,
    /// The project a copy goes into, and the settings that name its folder;
    /// set whenever any file is copied.
    into: Option<(String, hylla_settings::SettingsDb)>,
}

/// Files ready to attach: each where it lies, or its copy in the project.
#[derive(Default)]
struct LandedFiles {
    files: Vec<hylla_work::AttachmentFile>,
    /// The copies this call saved, removed again when what they were for is
    /// not written.
    copies: Vec<std::path::PathBuf>,
}

impl LandedFiles {
    /// Removes every copy saved for a write that did not happen.
    fn discard(&self) {
        for copy in &self.copies {
            if let Err(e) = hylla_work::new_file::remove_written(copy) {
                // The copy holds bytes the caller named, in the project's
                // own attachments folder; the refusal already says why.
                tracing::warn!(path = %copy.display(), error = %e, "could not remove an unused attachment copy");
            }
        }
    }
}

fn is_mention(link: &LinkWire) -> bool {
    matches!(link.target, LinkTargetWire::Person { .. })
}

/// Ask the core before a batch can land an earlier item, or a mention can mint an id.
fn check_wire_text(
    tool: &'static str,
    headline: Option<&str>,
    body: &str,
    links: &[LinkWire],
) -> Result<(), CardToolError> {
    let keys = links.iter().map(|l| l.key.as_str());
    hylla_work::check_link_keys(keys.clone())
        .and_then(|()| hylla_work::check_link_text(headline, body, keys))
        .map_err(|e| CardToolError::refused_or_work(tool, WorkError::Link(e)))
}

/// An item's links made ready for its write, and the copies pinning them saved into the
/// project, which go again when the write does not land.
#[derive(Default)]
struct WireLinks {
    links: hylla_work::ItemLinks,
    copies: Vec<std::path::PathBuf>,
}

impl WireLinks {
    /// Removes every copy saved for a write that did not happen.
    fn discard(&self) {
        remove_link_copies(&self.copies);
    }
}

/// Removes copies saved for links of a write that did not happen. A copy left behind holds bytes
/// the caller named, in the project's own attachments folder, and the refusal already says why.
fn remove_link_copies(copies: &[std::path::PathBuf]) {
    for copy in copies {
        if let Err(e) = hylla_work::new_file::remove_written(copy) {
            tracing::warn!(path = %copy.display(), error = %e, "could not remove a copy made for a link");
        }
    }
}

impl HyllaServer {
    /// `wire` made ready for the write of an item on `card` (`None` for a new card). A card is
    /// named by a key the caller reaches, and a comment must be on such a card; a person by a
    /// name the board knows; a file is pinned where it lies in the project, or copied in from
    /// outside it, reusing a copy the card already holds. No trust is recorded for any file: an
    /// agent's link is the agent's, so the person is asked before it first opens. Every check
    /// runs before anything is written, and a refusal removes the copies already made.
    async fn wire_links(
        &self,
        tool: &'static str,
        work: &WorkGraph,
        card: Option<&NodeId>,
        wire: Vec<LinkWire>,
    ) -> Result<WireLinks, CardToolError> {
        self.wire_links_in_plan(tool, work, card, wire, None).await
    }

    async fn wire_links_in_plan(
        &self,
        tool: &'static str,
        work: &WorkGraph,
        card: Option<&NodeId>,
        wire: Vec<LinkWire>,
        planned: Option<(&BoardPlan, usize)>,
    ) -> Result<WireLinks, CardToolError> {
        self.wire_links_in_plan_between(tool, work, card, wire, planned, || async {})
            .await
    }

    /// [`wire_links_in_plan`](Self::wire_links_in_plan), with `between` run once, after the
    /// access check takes its pin and before it reads the caller's sight: where a column can
    /// turn private unseen by the rows read at that pin.
    async fn wire_links_in_plan_between<F, Fut>(
        &self,
        tool: &'static str,
        work: &WorkGraph,
        card: Option<&NodeId>,
        wire: Vec<LinkWire>,
        planned: Option<(&BoardPlan, usize)>,
        between: F,
    ) -> Result<WireLinks, CardToolError>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        if wire.is_empty() {
            return Ok(WireLinks::default());
        }
        for link in &wire {
            if let LinkTargetWire::Card { card_id } = &link.target {
                check_card_key(tool, "links[].target.card_id", card_id)?;
            }
        }
        let settings = self
            .settings_db()
            .map_err(|_| CardToolError::SettingsNotConfigured { tool })?;
        let names = settings
            .board_names()
            .await
            .map_err(|source| CardToolError::settings(tool, READING_NAMES, source))?;
        let mut done = WireLinks {
            links: hylla_work::ItemLinks {
                links: Vec::with_capacity(wire.len()),
                names,
            },
            copies: Vec::new(),
        };
        match self
            .resolve_wire(tool, work, card, wire, &mut done, planned, between)
            .await
        {
            Ok(()) => Ok(done),
            Err(e) => {
                done.discard();
                Err(e)
            }
        }
    }

    /// [`wire_links`](Self::wire_links), noting each copy in `done` as it is made, with
    /// `between` run between the pin and the read of the caller's sight.
    #[allow(clippy::too_many_arguments)]
    async fn resolve_wire<F, Fut>(
        &self,
        tool: &'static str,
        work: &WorkGraph,
        card: Option<&NodeId>,
        wire: Vec<LinkWire>,
        done: &mut WireLinks,
        planned: Option<(&BoardPlan, usize)>,
        between: F,
    ) -> Result<(), CardToolError>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        let settings = self
            .settings_db()
            .map_err(|_| CardToolError::SettingsNotConfigured { tool })?;
        let work_err = |source| CardToolError::work(tool, source);
        // Only a file link reuses a copy the card holds, so links to anything else read none.
        let links_a_file = wire
            .iter()
            .any(|l| matches!(l.target, LinkTargetWire::File { .. }));
        let mut reusable: Vec<hylla_work::AttachmentFile> = match card {
            Some(card) if links_a_file => work
                .card_files(card)
                .await
                .map_err(work_err)?
                .into_iter()
                .filter_map(|node| node.attachment)
                .collect(),
            _ => Vec::new(),
        };
        let mut project: Option<Option<String>> = None;
        // Every target passes the one access check, keyed on the caller,
        // before it is read. Each is looked up alone at one pin,
        // so the check costs a row or two per link, never a read of the board.
        // The pin is taken before the caller's sight, so each row read at it
        // is judged by columns read after it.
        let at = work.high_water().await.map_err(work_err)?;
        between().await;
        let sight = self.sight(tool).await?;
        let ahead = DecisionsAhead::default();
        for LinkWire { key, target } in wire {
            let bad = |reason: String| CardToolError::BadLink {
                tool,
                key: key.clone(),
                reason,
            };
            let target = match target {
                LinkTargetWire::Card { card_id } => {
                    let reached = self.reached(tool, Some(&card_id))?.to_owned();
                    let prior = planned.and_then(|(plan, count)| {
                        plan.cards
                            .get(&reached)
                            .filter(|card| plan.created[..count].contains(&card.id))
                    });
                    let id = if let Some(card) = prior {
                        if !sight.sees_place(Place::Card {
                            column: card.column.as_deref(),
                        }) {
                            return Err(CardToolError::CardNotFound {
                                tool,
                                card_id: reached,
                            });
                        }
                        card.id.clone()
                    } else {
                        // Its own row checks a card in a column; a run's card keeps its
                        // column in its text, so only the stored check can place it.
                        let node = self.existing_card(work, tool, &reached).await?;
                        if node.column.is_none()
                            && !sees_target(&sight, work, &ahead, at, Subject::Card(&node.id))
                                .await
                                .map_err(work_err)?
                        {
                            return Err(CardToolError::CardNotFound {
                                tool,
                                card_id: reached,
                            });
                        }
                        node.id
                    };
                    hylla_work::NewLinkTarget::Card(id)
                }
                LinkTargetWire::Comment { node_id } => {
                    // Anything but a comment on a card the caller reaches is refused in the
                    // words used for an id that names nothing, so no refusal says what the id
                    // is or where it lives.
                    let unseen = || bad(format!("no comment has the id {node_id:?}"));
                    let id = super::search::parse_node_id(node_id.clone());
                    if !sees_target(&sight, work, &ahead, at, Subject::Entry(&id))
                        .await
                        .map_err(work_err)?
                    {
                        return Err(unseen());
                    }
                    let node = match work.node(&id).await {
                        Ok(node) if node.kind.is_entry() => node,
                        Ok(_)
                        | Err(WorkError::Storage(hylla_storage::StorageError::NodeNotFound {
                            ..
                        })) => return Err(unseen()),
                        Err(source) => return Err(work_err(source)),
                    };
                    let on = entry_card(work, &node)
                        .await
                        .map_err(work_err)?
                        .ok_or_else(unseen)?;
                    let key_of = work.key_of(&on).await.map_err(work_err)?;
                    if !reaches_stored(tool, self.board_caller(tool)?, &on, &key_of)? {
                        return Err(unseen());
                    }
                    match self.existing_card(work, tool, &key_of).await {
                        Ok(_) => {}
                        Err(CardToolError::CardNotFound { .. }) => return Err(unseen()),
                        Err(other) => return Err(other),
                    }
                    hylla_work::NewLinkTarget::Comment(id)
                }
                LinkTargetWire::Person { name } => {
                    if !sight.sees_place(Place::Person) {
                        return Err(bad(format!("no one on this board goes by {name:?}")));
                    }
                    let id = hylla_work::mention_id(settings, &done.links.names, &name)
                        .await
                        .map_err(|source| CardToolError::settings(tool, FINDING_MENTION, source))?
                        .ok_or_else(|| {
                            bad(format!(
                                "no one on this board goes by {name:?}; a person is linked by the name they write under"
                            ))
                        })?;
                    hylla_work::NewLinkTarget::Person(id)
                }
                LinkTargetWire::File {
                    path,
                    lines,
                    branch,
                } => {
                    let open = match &project {
                        Some(open) => open.clone(),
                        None => project
                            .insert(self.attach_project(tool, work, settings).await?)
                            .clone(),
                    };
                    // A file in an attachments folder is a project file like any other.
                    if !sight.sees_place(Place::ProjectFile) {
                        return Err(bad(format!("{path:?} cannot be linked")));
                    }
                    let lines = lines
                        .map(|l| hylla_work::LineRange::new(l.start, l.end))
                        .transpose()
                        .map_err(|e| CardToolError::refused_or_work(tool, WorkError::Link(e)))?;
                    // With no project, the file's own folder stands for one, so a file in a
                    // repository is still pinned to its commit.
                    let dir = match open {
                        Some(dir) => dir,
                        None => std::path::Path::new(&path)
                            .parent()
                            .and_then(|p| p.to_str())
                            .map(str::to_owned)
                            .ok_or_else(|| bad(format!("{path:?} has no folder")))?,
                    };
                    let pinned = hylla_work::pin_file_reusing(
                        work,
                        settings,
                        &dir,
                        &path,
                        lines,
                        branch.as_deref(),
                        &reusable,
                    )
                    .await
                    .map_err(|e| match e {
                        hylla_work::new_file::NewFileError::Work(w) => {
                            CardToolError::refused_or_work(tool, w)
                        }
                        other => CardToolError::AttachmentCopy {
                            tool,
                            source: Box::new(other),
                        },
                    })?;
                    if pinned.made_copy {
                        done.copies
                            .push(std::path::PathBuf::from(pinned.file.path()));
                        reusable.push(pinned.file.clone());
                    }
                    hylla_work::NewLinkTarget::File {
                        pinned: Box::new(pinned),
                        lines,
                    }
                }
            };
            done.links.links.push(hylla_work::NewLink { key, target });
        }
        // Read again: a mention may have made the id its person writes under.
        done.links.names = settings
            .board_names()
            .await
            .map_err(|source| CardToolError::settings(tool, READING_NAMES, source))?;
        Ok(())
    }
}

impl HyllaServer {
    /// [`wire_links`](Self::wire_links) for a reply on the card keyed `card_key`.
    async fn question_links(
        &self,
        tool: &'static str,
        work: &WorkGraph,
        card_key: &str,
        wire: Vec<LinkWire>,
    ) -> Result<WireLinks, CardToolError> {
        let card = work
            .id_for(WorkNodeKind::Card, card_key)
            .map_err(|source| CardToolError::refused_or_work(tool, source))?;
        self.wire_links(tool, work, Some(&card), wire).await
    }
}

/// The card a batch item's links may reuse copies from: `card`, unless an earlier item of the
/// same batch makes it, when nothing is on it yet to reuse.
fn planned_link_card<'c>(plan: &BoardPlan, card: Option<&'c NodeId>) -> Option<&'c NodeId> {
    card.filter(|id| !plan.created.contains(id))
}

/// Whether `sight` sees a link's target, read at the pin `at` from the target's own rows: the
/// one access check, at a row or two per target.
async fn sees_target(
    sight: &Sight,
    work: &WorkGraph,
    ahead: &DecisionsAhead,
    at: Snapshot,
    subject: Subject<'_>,
) -> Result<bool, WorkError> {
    match subject {
        Subject::Person => Ok(sight.sees_place(Place::Person)),
        Subject::ProjectFile => Ok(sight.sees_place(Place::ProjectFile)),
        Subject::Card(id) | Subject::Entry(id) | Subject::Attachment(id) => {
            sight.sees_stored(work, ahead, id, at).await
        }
    }
}

/// The card the thread entry `node` is on: through its `on` edge, or for an answer through the
/// question it answers.
async fn entry_card(work: &WorkGraph, node: &WorkNode) -> Result<Option<NodeId>, WorkError> {
    let edge_to = |id: NodeId, kind: WorkEdgeKind| async move {
        Ok::<_, WorkError>(
            work.edges_from(&id)
                .await?
                .into_iter()
                .find(|e| e.kind == kind)
                .map(|e| e.to),
        )
    };
    match node.kind {
        WorkNodeKind::Answer => match edge_to(node.id.clone(), WorkEdgeKind::Answers).await? {
            Some(question) => edge_to(question, WorkEdgeKind::On).await,
            None => Ok(None),
        },
        _ => edge_to(node.id.clone(), WorkEdgeKind::On).await,
    }
}

/// `links` as an agent reads them: a card by its key, a person with the name `names` knows them
/// by now, when it knows one. Each target passes `shows`, the one access check, before anything
/// of it is read; one the caller may not see reads as unseen.
fn link_dtos(
    head: &WorkHead,
    names: Option<&hylla_settings::BoardNames>,
    links: &[hylla_work::Link],
    shows: Shows<'_>,
) -> Result<Vec<LinkDto>, WorkError> {
    let span = |l: &hylla_work::LineRange| LinkSpan {
        start: l.start,
        end: l.end,
    };
    links
        .iter()
        .map(|link| {
            let subject = match &link.target {
                hylla_work::LinkTarget::Card { id } => Subject::Card(id),
                hylla_work::LinkTarget::Comment { id, .. } => Subject::Entry(id),
                hylla_work::LinkTarget::File { attachment, .. } => Subject::Attachment(attachment),
                hylla_work::LinkTarget::Person { .. } => Subject::Person,
            };
            if !shows(subject)? {
                return Ok(LinkDto {
                    key: link.key.clone(),
                    target: LinkTargetDto::Unseen,
                });
            }
            let target = match &link.target {
                hylla_work::LinkTarget::Card { id } => LinkTargetDto::Card {
                    card_id: head.key(id)?.to_owned(),
                    node_id: id.to_string(),
                },
                hylla_work::LinkTarget::Comment { id, card } => LinkTargetDto::Comment {
                    node_id: id.to_string(),
                    card_id: card
                        .as_ref()
                        .and_then(|c| head.key(c).ok())
                        .map(str::to_owned),
                },
                hylla_work::LinkTarget::File { attachment, lines } => LinkTargetDto::File {
                    attachment_id: attachment.to_string(),
                    lines: lines.as_ref().map(span),
                },
                hylla_work::LinkTarget::Person { id } => {
                    let id = id.to_string();
                    LinkTargetDto::Person {
                        name: names.and_then(|n| n.name_of_id(&id).map(str::to_owned)),
                        id,
                    }
                }
            };
            Ok(LinkDto {
                key: link.key.clone(),
                target,
            })
        })
        .collect()
}

/// Saves the copy of every file that goes in as one, before anything else is
/// written: a copy that fails then refuses the call with nothing written,
/// and the copies already made are removed.
async fn land_files(
    work: &WorkGraph,
    tool: &'static str,
    probed: ProbedFiles,
) -> Result<LandedFiles, CardToolError> {
    let mut landed = LandedFiles::default();
    for (file, copy) in probed.files {
        let file = match (&probed.into, copy) {
            (Some((project, settings)), true) => {
                match copied_in(work, settings, tool, project, file.path()).await {
                    Ok(copied) => {
                        landed.copies.push(std::path::PathBuf::from(copied.path()));
                        copied
                    }
                    Err(e) => {
                        landed.discard();
                        return Err(e);
                    }
                }
            }
            _ => file,
        };
        landed.files.push(file);
    }
    Ok(landed)
}

async fn attach_files(
    work: &WorkGraph,
    tool: &'static str,
    target: &NodeId,
    author: &Author,
    landed: Vec<hylla_work::AttachmentFile>,
) -> Result<Vec<AttachmentDto>, CardToolError> {
    let mut written = Vec::with_capacity(landed.len());
    for file in landed {
        let node = work
            .attach(target, author.clone(), file)
            .await
            .map_err(|source| CardToolError::refused_or_work(tool, source))?;
        // A file attached here is never a markup copy: a markup copy rides its
        // comment.
        written.extend(attachment_dto(&node, None));
    }
    Ok(written)
}

/// A copy of `source` saved into `project`'s attachments folder, read back as
/// an attach reads it.
async fn copied_in(
    work: &WorkGraph,
    settings: &hylla_settings::SettingsDb,
    tool: &'static str,
    project: &str,
    source: &str,
) -> Result<hylla_work::AttachmentFile, CardToolError> {
    hylla_work::new_file::copy_into_project(work, settings, project, source)
        .await
        .map_err(|source| CardToolError::AttachmentCopy {
            tool,
            source: Box::new(source),
        })
}

/// The declared columns, and the ones a card entering asks the developer in.
/// Read from the declaration, never named here: the column registry is open.
struct BoardColumns {
    /// The columns as read, for the checks every surface shares.
    read: hylla_work::BoardColumns,
    declared: hylla_work::DeclaredColumns,
}

impl BoardColumns {
    fn needs_human(&self, column: &str) -> bool {
        self.read
            .list()
            .iter()
            .any(|c| c.name == column && c.needs_human)
    }

    /// Refuses a column whose cards are the person's alone.
    fn admit_agent(&self, tool: &'static str, column: &str) -> Result<(), CardToolError> {
        if self.read.is_private(column) {
            return Err(CardToolError::PrivateColumn {
                tool,
                column: column.to_owned(),
            });
        }
        Ok(())
    }
}

/// The board as the checked items so far will leave it, so a later item is
/// checked against what the earlier ones write before any of them lands.
#[derive(Default)]
struct BoardPlan {
    /// Cards read or created so far, by key, as those items leave them.
    cards: HashMap<String, PlannedCard>,
    /// Ids the items so far create.
    created: Vec<NodeId>,
    columns: Option<BoardColumns>,
}

/// What a check needs to know of one card.
#[derive(Clone)]
struct PlannedCard {
    id: NodeId,
    column: Option<String>,
    title: Option<String>,
    body: String,
    /// Off the default board read.
    archived: bool,
}

/// A checked `create`.
struct CreateStep {
    new: NewCard,
    refs: Vec<CorpusRef>,
    related: Vec<NodeId>,
    parent: Option<NodeId>,
    /// The column needs the developer.
    asks: bool,
    /// What the sender is told of the card's recipients.
    not_held: Option<NotHeldOutput>,
    /// Files probed before any write, attached once the card lands.
    files: ProbedFiles,
    /// What the card's text links to, resolved before any write.
    links: WireLinks,
}

/// A checked `move`.
struct MoveStep {
    card_key: String,
    author: Author,
    column: String,
    /// Where in the column; `None` arrives on top.
    position: Option<usize>,
    /// The target column needs the developer.
    asks: bool,
}

/// A checked `archive` or `unarchive`.
struct ArchiveStep {
    reach: Option<ArchiveReach>,
    tool: &'static str,
    card_key: String,
    author: Author,
    archived: bool,
}

/// A checked question to the developer.
struct AskStep {
    card_key: String,
    question: NewQuestion,
    related: Vec<NodeId>,
    /// What the sender is told of the question's recipients.
    not_held: Option<NotHeldOutput>,
    /// Files probed before any write, attached before the push.
    files: ProbedFiles,
    /// What the question links to, resolved before any write.
    links: WireLinks,
}

/// A checked attach.
struct AttachStep {
    card_key: String,
    /// The card, or the node on it the files hang on.
    target: NodeId,
    author: Author,
    /// Files probed before any write.
    files: ProbedFiles,
}

/// A patch as `hylla_card_patch` and a batch `edit` name it.
struct PatchRequest {
    card_key: String,
    version: String,
    title: Option<String>,
    ops: Vec<PatchOpWire>,
    links_add: Vec<LinkWire>,
    links_remove: Vec<String>,
}

/// A checked patch: the card at the version read, its new text, and its links by key.
struct PatchStep {
    tool: &'static str,
    card_key: String,
    card: WorkNode,
    author: Author,
    title: Option<String>,
    /// The text with every op applied; `None` when no op was given.
    body: Option<String>,
    /// The links added, resolved, with the copies made for them.
    links: WireLinks,
    links_remove: Vec<String>,
}

/// A checked acknowledgement of one item addressed to this serve.
struct AckStep {
    card_key: String,
    item: NodeId,
}

/// A checked orchestrator board write.
enum BoardStep {
    Create(CreateStep),
    Move(MoveStep),
    Archive(ArchiveStep),
    Ask(AskStep),
    Note(NoteStep),
    Attach(AttachStep),
    /// Boxed: a patch step carries the whole card it edits, several times the
    /// size of every other step, and each queued batch item would pay for it.
    Edit(Box<PatchStep>),
    Ack(AckStep),
}

/// A checked comment, question or outcome on a card.
struct NoteStep {
    tool: &'static str,
    kind: WorkNodeKind,
    card_key: String,
    card: NodeId,
    /// What a push about this note names the card by: its title, or a run
    /// card's key.
    card_name: String,
    author: Author,
    body: String,
    /// The card is off the board read, as the items before this one leave it.
    archived: bool,
    /// A comment sent as an escalation.
    escalate: bool,
    /// A declared entry label, checked before the step was made.
    label: Option<String>,
    /// The words the board shows for `label`, as the person declared them.
    label_words: Option<String>,
    /// `Some(false)`: the writer asked that it notify no one.
    notify: Option<bool>,
    /// The sessions it is for; empty, the developer alone.
    to: Vec<String>,
    /// What the sender is told of `to`.
    not_held: Option<NotHeldOutput>,
    /// What a comment's text links to, resolved before the write.
    links: WireLinks,
}

impl NoteStep {
    /// A comment is news to whoever it is for, unless the developer wrote it
    /// or its writer asked that it notify no one; an escalation always is.
    fn is_news(&self) -> bool {
        self.kind == WorkNodeKind::Comment
            && !self.author.is_developer()
            && (self.escalate || self.notify != Some(false))
    }

    /// A comment reaches whoever it is for when it is news and its card is on
    /// the board: an archived card is not, so a tap would find nothing.
    fn reaches(&self) -> bool {
        self.is_news() && !self.archived
    }

    /// A comment is pushed to the developer's phone when it reaches its
    /// recipients and he is one of them.
    fn notifies(&self) -> bool {
        self.reaches() && tells_developer(&self.to)
    }

    /// What the entry records about itself: its label, and
    /// whether it notifies. An outcome is never sent, so it says nothing of
    /// notifying.
    fn meta(&self) -> EntryMeta {
        let notify = match self.kind {
            WorkNodeKind::Comment => Some(self.reaches()),
            WorkNodeKind::Question => Some(true),
            _ => None,
        };
        EntryMeta {
            label: self.label.clone(),
            notify,
        }
    }

    /// The line a push about this entry shows: what it is, in the words the
    /// board shows for its label (an escalation's is the board's escalation
    /// label), then the card.
    fn push_title(&self) -> String {
        match self.label_words.as_ref().or(self.label.as_ref()) {
            Some(label) => format!("{label}: {}", self.card_name),
            None => self.card_name.clone(),
        }
    }

    /// Refuses, before anything is written, an escalation that could not do
    /// what it says: one written as the developer, whom it is meant to tell,
    /// or one on an archived card, which no board shows on top.
    fn check_escalation(&self) -> Result<(), CardToolError> {
        if !self.escalate {
            return Ok(());
        }
        if self.author.is_developer() {
            return Err(CardToolError::EscalateAsDeveloper {
                tool: self.tool,
                author: self.author.as_str().to_owned(),
            });
        }
        if self.archived {
            return Err(CardToolError::EscalateArchived {
                tool: self.tool,
                card_id: self.card_key.clone(),
            });
        }
        Ok(())
    }
}

/// A checked batch item of either batch.
enum Planned {
    Board(BoardStep),
    Note(NoteStep),
}

impl Planned {
    /// Removes the copies made for this item's links, for an item that will not be written.
    fn discard_links(&self) {
        let links = match self {
            Self::Board(BoardStep::Create(step)) => &step.links,
            Self::Board(BoardStep::Ask(step)) => &step.links,
            Self::Board(BoardStep::Note(note)) | Self::Note(note) => &note.links,
            Self::Board(BoardStep::Edit(step)) => &step.links,
            Self::Board(
                BoardStep::Move(_)
                | BoardStep::Archive(_)
                | BoardStep::Attach(_)
                | BoardStep::Ack(_),
            ) => {
                return;
            }
        };
        links.discard();
    }
}

/// Removes the copies made for the links of `steps`, none of which will be written.
fn discard_planned<'s>(steps: impl IntoIterator<Item = &'s Planned>) {
    for step in steps {
        step.discard_links();
    }
}

/// The live audit run a batch records its items in.
struct ItemAudit {
    audit: hylla_audit::AuditDb,
    run_id: String,
}

impl ItemAudit {
    /// Records the item as pending before it runs; returns its row's seq.
    async fn start(&self, tool: &str, args: &serde_json::Value) -> Result<i64, String> {
        let args_json = serde_json::to_string(args).map_err(|e| e.to_string())?;
        let ts_ms = crate::epoch_ms().map_err(|e| e.message.to_string())?;
        self.audit
            .start_live_tool_call(
                &self.run_id,
                &hylla_audit::LiveToolCallStart {
                    ts_ms,
                    tool_name: tool.to_owned(),
                    args_json,
                },
            )
            .await
            .map(|pending| pending.record.seq)
            .map_err(|e| e.to_string())
    }

    /// Finishes the item's row with the exact outcome it reports.
    async fn finish(&self, seq: i64, outcome: &BatchItemOutcome) -> Result<(), String> {
        let payload = serde_json::to_vec(outcome).map_err(|e| e.to_string())?;
        let result_bytes = i64::try_from(payload.len()).map_err(|e| e.to_string())?;
        let result_digest = crate::result_digest(&payload).map_err(|e| e.message.to_string())?;
        self.audit
            .finish_live_tool_call(
                &self.run_id,
                seq,
                &hylla_audit::LiveToolCallFinish {
                    result_digest,
                    result_bytes,
                    is_error: outcome.status != BatchItemStatus::Landed,
                },
            )
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

/// Refuses a card that could not be asked about as a question, as
/// [`WorkGraph::ask_about_card`] would. Its stored text is carried, never sized.
fn check_card_question(
    limits: &WorkLimits,
    title: Option<&str>,
    body: &str,
) -> Result<(), WorkError> {
    let (title, body) = hylla_work::card_question_text(title, body)?;
    limits.without_text_limits().check_title(&title)?;
    limits.without_text_limits().check_body("body", &body)
}

fn failed_outcome(
    index: usize,
    tool: &str,
    status: BatchItemStatus,
    err: &CardToolError,
) -> BatchItemOutcome {
    BatchItemOutcome {
        index,
        tool: tool.to_owned(),
        status,
        result: None,
        error: Some(BatchItemError {
            hylla_error: err.code().to_owned(),
            message: err.to_string(),
        }),
    }
}

/// Which items landed, in words a reader acts on.
fn landed_summary(items: &[BatchItemOutcome]) -> String {
    let with = |status| {
        items
            .iter()
            .filter(|i| i.status == status)
            .map(|i| i.index.to_string())
            .collect::<Vec<_>>()
    };
    let landed = with(BatchItemStatus::Landed);
    let partial = with(BatchItemStatus::Partial);
    let mut out = if landed.is_empty() {
        "no item landed".to_owned()
    } else {
        format!("items landed: {}", landed.join(", "))
    };
    if !partial.is_empty() {
        out.push_str(&format!(
            "; card landed without its question: {}",
            partial.join(", ")
        ));
    }
    out
}

fn parse_refs(refs: Vec<CorpusRefWire>) -> Result<Vec<CorpusRef>, WorkError> {
    refs.into_iter().map(CorpusRefWire::parse).collect()
}

fn parse_work_refs(ids: Vec<String>) -> Vec<NodeId> {
    ids.into_iter().map(super::search::parse_node_id).collect()
}

#[tool_router(router = card_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Reads one card; its comments, questions and outcomes only when asked.
    #[tool(
        name = "hylla_card_get",
        description = "Reads one kanban card: its own text, parent_card_id and the counts of its comments, questions (and answers) and outcomes. The comments, questions and outcomes themselves are left out unless include_threads is true, and threads_omitted says so; read one entry with hylla_board_entry_get. The lines recording a move, pin, style, archive, edit, re-parent or recipients change are its history, not its thread: the orchestrator reads them with hylla_card_history. A card-pinned agent reads only its pinned card: the reply's card_id is your own card's key, the one a link to your card names. The orchestrator reads any card, by its whole key or the start of exactly one key; a start several keys share is refused naming them. include_position true also gives the card's position, its place in its column counted from 0; counting it reads every card in that column. Without it, pinned, saved_order_index and updated_seq still order the column, as saved_order_index says. duties lists the card's duties: who answers for each, who holds it, its state and what it waits on; a blocker you cannot see is only counted, and duties_unreadable counts duty rows that could not be read."
    )]
    async fn hylla_card_get_tool(
        &self,
        Parameters(params): Parameters<CardGetParams>,
    ) -> Result<Json<CardDto>, rmcp::ErrorData> {
        self.run_card_get(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Reads one thread entry and the card it is on.
    #[tool(
        name = "hylla_board_entry_get",
        description = "Reads one comment, question, answer, outcome or board-change line: give its id as entry_id (the node_id a board search reason, a card read or a card's history names, or a channel event's item_id). Returns its kind, author, text, when it was sent, and the key of the card it is on. Related entries (a question's answers, an answer's question, follow-ups) come as node ids only, never their text. An entry on a card you cannot read is refused exactly as an id that names nothing; a card-pinned agent reads only entries on its own card."
    )]
    async fn hylla_board_entry_get_tool(
        &self,
        Parameters(params): Parameters<BoardEntryGetParams>,
    ) -> Result<Json<BoardEntryOutput>, rmcp::ErrorData> {
        self.run_board_entry_get(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Lists one card's child cards by key and title.
    #[tool(
        name = "hylla_card_children",
        description = "Lists the child cards of one card by key, title and column, never their text, in the order they came under it: read one with hylla_card_get. The orchestrator names any card with card_key, by its whole key or the start of exactly one key; a card-pinned agent names its own card and sees no child it cannot read. Only children you can read are listed or counted in total. limit pages the list: a cut is reported as truncated with next_cursor, which cursor takes for the next page."
    )]
    async fn hylla_card_children_tool(
        &self,
        Parameters(params): Parameters<CardChildrenParams>,
    ) -> Result<Json<CardChildrenOutput>, rmcp::ErrorData> {
        self.run_card_children(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Comments on the card the caller reaches.
    #[tool(
        name = "hylla_card_comment",
        description = "Adds a comment to a kanban card and notifies the developer as a question does, unless he wrote it or the card is archived, when notify says archived. A card-pinned agent writes on its pinned card as itself and can name no other card. The orchestrator names the card with card_key and the writer with author, and with escalate true sends it as an escalation, which also puts the card back on top of its column; an escalation on an archived card, or written as developer, is refused. The orchestrator may address it with to, e.g. [\"planner\"]: each named session gets it over its board channel, and the developer's phone is told only when to is omitted or names developer (notify says elsewhere). The body is Markdown, shown rendered. links ties the text to cards, comments, files and people: give each a key and write [label](./ref/<key>) in the text; a file link attaches the file to the card, pinned to the commit HEAD is at in its folder, so it always shows the lines linked, and whoever opens it in Hylla is asked first whether they trust the file; a person link mentions someone on the card or named in to, by the name they write under, and sends nothing (only to sends); a card may link itself, by the card_id hylla_card_get returns. Every link in the list must be named in the text. Every ./ref/ link in the text must have a key in the list. A write that breaks either rule is refused."
    )]
    async fn hylla_card_comment_tool(
        &self,
        Parameters(params): Parameters<CardCommentParams>,
    ) -> Result<Json<CardWriteOutput>, rmcp::ErrorData> {
        self.run_card_comment(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    #[tool(
        name = "hylla_board_pending",
        description = "Lists this channel author's unreceived board items without writing receipts. Includes card and item ids and delivery state. Optional limit and cursor page the full visible pending set; truncated and next_cursor report omitted items. total is null unless the whole set was scanned from the beginning. A pinned channel sees only its own card."
    )]
    async fn hylla_board_pending_tool(
        &self,
        Parameters(params): Parameters<BoardPendingParams>,
    ) -> Result<Json<BoardPendingOutput>, rmcp::ErrorData> {
        self.run_board_pending(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    #[tool(
        name = "hylla_card_ack_batch",
        description = "Records receipt of named board items for this channel author in one atomic write. Every card and item is validated before any receipt is written. A pinned channel can acknowledge only its own card; repeated items are returned once and already received items write nothing."
    )]
    async fn hylla_card_ack_batch_tool(
        &self,
        Parameters(params): Parameters<CardAckBatchParams>,
    ) -> Result<Json<CardAckBatchOutput>, rmcp::ErrorData> {
        self.run_card_ack_batch(params)
            .await
            .map(|items| Json(CardAckBatchOutput { items }))
            .map_err(rmcp::ErrorData::from)
    }

    /// Records that this serve's channel author read one board item.
    #[tool(
        name = "hylla_card_ack",
        description = "Records that you read one board item a channel event brought you: pass the event's card_id as card_key and its item_id. Only a serve started with --board-channel can, only for an item on that card addressed to its author, and a pinned serve only on its own card. Once recorded the item is never offered to a session again; a second call writes nothing and returns the first receipt."
    )]
    async fn hylla_card_ack_tool(
        &self,
        Parameters(params): Parameters<CardAckParams>,
    ) -> Result<Json<CardAckOutput>, rmcp::ErrorData> {
        self.run_card_ack(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Asks a question on the pinned card as the pinned agent.
    #[tool(
        name = "hylla_card_ask",
        description = "Raises a question on the pinned kanban card as the pinned agent. The body is Markdown, shown rendered. links ties the text to cards, comments, files and people: give each a key and write [label](./ref/<key>) in the text; a file link attaches the file to the card, pinned to the commit HEAD is at in its folder, so it always shows the lines linked, and whoever opens it in Hylla is asked first whether they trust the file; a person link mentions someone on the card or named in to, by the name they write under, and sends nothing (only to sends); a card may link itself, by the card_id hylla_card_get returns. Every link in the list must be named in the text. Every ./ref/ link in the text must have a key in the list. A write that breaks either rule is refused."
    )]
    async fn hylla_card_ask_tool(
        &self,
        Parameters(params): Parameters<CardWriteParams>,
    ) -> Result<Json<CardWriteOutput>, rmcp::ErrorData> {
        self.run_card_ask(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Records an outcome on the card the caller reaches.
    #[tool(
        name = "hylla_card_outcome",
        description = "Records an outcome on a kanban card. A card-pinned agent writes on its pinned card as itself and can name no other card. The orchestrator names the card with card_key and the writer with author. The body is Markdown, shown rendered. links ties the text to cards, comments, files and people: give each a key and write [label](./ref/<key>) in the text; a file link attaches the file to the card, pinned to the commit HEAD is at in its folder, so it always shows the lines linked, and whoever opens it in Hylla is asked first whether they trust the file; a person link mentions someone on the card or named in to, by the name they write under, and sends nothing (only to sends); a card may link itself, by the card_id hylla_card_get returns. Every link in the list must be named in the text. Every ./ref/ link in the text must have a key in the list. A write that breaks either rule is refused."
    )]
    async fn hylla_card_outcome_tool(
        &self,
        Parameters(params): Parameters<CardNoteParams>,
    ) -> Result<Json<CardWriteOutput>, rmcp::ErrorData> {
        self.run_card_note("hylla_card_outcome", WorkNodeKind::Outcome, params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Lists the cards on the board; their comments and questions only when asked.
    #[tool(
        name = "hylla_board_get",
        description = "Orch-only: lists kanban cards with the counts of their comments, questions and outcomes. The comments, questions and outcomes themselves are left out unless include_threads is true, and filtered.threads_omitted says so; read one entry with hylla_board_entry_get. The lines recording each card's moves and other changes are in hylla_card_history. Archived cards are left out unless include_archived is true. Optional filters keep only cards in given columns, given cards (card_ids), or changed after an updated_seq (changed_since). The filtered field counts what each filter left out; under card_ids it holds no on_board or archived count, because no other card is read, and naming an archived card without include_archived refuses the read. include_position true also gives each card's position, its place in its column counted from 0; counting it reads every card in those columns. Without it, pinned, saved_order_index and updated_seq still order each column, as saved_order_index says."
    )]
    async fn hylla_board_get_tool(
        &self,
        Parameters(params): Parameters<BoardGetParams>,
    ) -> Result<Json<BoardOutput>, rmcp::ErrorData> {
        self.run_board_get(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Posts a card to a declared column.
    #[tool(
        name = "hylla_card_create",
        description = "Orch-only: posts a kanban card to a declared column, with a title, full text, optional refs to corpus nodes and work nodes, and an optional parent card. The text is Markdown, shown rendered. A column declared needs_human makes the card ask the developer once: a question from its title and text, pushed like any question; ask false makes the card there without asking him. to, e.g. [\"planner\"], sends the card to each named session over its board channel. links ties the text to cards, comments, files and people: give each a key and write [label](./ref/<key>) in the text; a file link attaches the file to the card, pinned to the commit HEAD is at in its folder, so it always shows the lines linked, and whoever opens it in Hylla is asked first whether they trust the file; a person link mentions someone on the card or named in to, by the name they write under, and sends nothing (only to sends), and on a new card whoever to names is on it; a card may link itself only once it is made, by the card_id hylla_card_get returns. Every link in the list must be named in the text. Every ./ref/ link in the text must have a key in the list. A write that breaks either rule is refused."
    )]
    async fn hylla_card_create_tool(
        &self,
        Parameters(params): Parameters<CardCreateParams>,
    ) -> Result<Json<CardWriteOutput>, rmcp::ErrorData> {
        self.run_card_create(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Moves a board card to a declared column, at a place in its order.
    #[tool(
        name = "hylla_card_move",
        description = "Moves a board card to a declared column, or to another place in its own column with position (0 is the top of the column's order). A serve that holds a corpus authority, or that is pinned to one card, cannot call it. A move with position, by a person or an agent, saves the column's whole order: each card keeps that place until its next activity. To get the places, first read with include_position true. Without position a card entering a column arrives on top. Refuses an undeclared column and a column private to the person. Records who moved it in the card's history (hylla_card_history), never in its thread. Entering a column declared needs_human makes the card ask the developer, once: a card whose own question is open or answered asks nothing again; ask false enters such a column without asking him. Ask a new question with hylla_question_ask. A move to Done, or another releasing column, by a serve with a board channel finishes that serve's own started duties on the card in the same write, frees the work that waited on them, and lists them in finished. It finishes nothing when the board's queue cannot be read or its names do not agree, or when the serve's name is one the queue holds and the serve is not the holder's own. When the serve has unfinished duties on the card, one that was never started, is on hold, or still waits on a blocker refuses the move, and so does an author other than the serve's own name. A move by anyone else stops the duties on the card, and the work that waited on them is freed. Moving any card with sub-cards into the queue's moves_into column, such as Running, starts every free card under it, at any depth, in the same write, and lists them by id in entered."
    )]
    async fn hylla_card_move_tool(
        &self,
        Parameters(params): Parameters<CardMoveParams>,
    ) -> Result<Json<CardMoveOutput>, rmcp::ErrorData> {
        self.run_card_move(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Hides a board card from the default board read.
    #[tool(
        name = "hylla_card_archive",
        description = "Orch-only: archives a board card. It leaves the default board read; the card, its history and its thread stay stored and readable with include_archived."
    )]
    async fn hylla_card_archive_tool(
        &self,
        Parameters(params): Parameters<CardArchiveParams>,
    ) -> Result<Json<CardStateOutput>, rmcp::ErrorData> {
        self.run_card_archive("hylla_card_archive", true, params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Returns an archived card to the board.
    #[tool(
        name = "hylla_card_unarchive",
        description = "Orch-only: returns an archived board card to the default board read."
    )]
    async fn hylla_card_unarchive_tool(
        &self,
        Parameters(params): Parameters<CardArchiveParams>,
    ) -> Result<Json<CardStateOutput>, rmcp::ErrorData> {
        self.run_card_archive("hylla_card_unarchive", false, params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Pins a board card to the top of its column, or unpins it.
    #[tool(
        name = "hylla_card_pin",
        description = "Orch-only: pins a board card to the top of its column, or unpins it. Pinned cards stay on top in every sort. Records who did it in the card's history (hylla_card_history)."
    )]
    async fn hylla_card_pin_tool(
        &self,
        Parameters(params): Parameters<CardPinParams>,
    ) -> Result<Json<CardStateOutput>, rmcp::ErrorData> {
        self.run_card_pin(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Changes a board card's title or text.
    #[tool(
        name = "hylla_card_edit",
        description = "Orch-only: changes a board card's title, its text, or both; the text is Markdown, shown rendered. The maker, a named editor or a session of type orch writing under the name it holds may edit an agent's card. Only the person may edit their own cards. Only the person or an orch writing under its live name claim may edit a system card. Anyone else is refused as not-the-author and adds a comment instead. editors, on its own, sets who besides the author may edit, by name, [] for no one: only the author names editors, and an editor cannot name more. On system cards only clearing old names is allowed. make_project_owned: true on its own permanently gives an agent's card to the project, clears editors and shows system as maker. Only an orch writing under its live name claim can do this here. hylla_card_history keeps earlier text and who changed what. to, on its own, changes who the card goes to: each name added is told once, by the card, and each name removed hears nothing more. A version from the caller's last read refuses a card changed since as drift. links replaces the card's links, and omitted keeps them: give each a key and write [label](./ref/<key>) in the text; a file link attaches the file to the card, pinned to the commit HEAD is at in its folder, so it always shows the lines linked, and whoever opens it in Hylla is asked first whether they trust the file; a person link mentions someone on the card or named in to, by the name they write under, and sends nothing (only to sends); a card may link itself, by the card_id hylla_card_get returns. links that leave out a link to a card whose work is still open, neither archived nor in a column board.settled declares, are refused as link-drop-open naming it: drop such a link by its key with hylla_card_patch links_remove. For partial edits use hylla_card_outline and hylla_card_patch. Every link in the list must be named in the text. Every ./ref/ link in the text must have a key in the list. A write that breaks either rule is refused."
    )]
    async fn hylla_card_edit_tool(
        &self,
        Parameters(params): Parameters<CardEditParams>,
    ) -> Result<Json<CardStateOutput>, rmcp::ErrorData> {
        self.run_card_edit(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// One board card's text as the units a patch names.
    #[tool(
        name = "hylla_card_outline",
        description = "Reads one board card's Markdown text as the units hylla_card_patch changes: each unit's kind (heading, paragraph, list_item, pipe_table_row and so on), its first and last line, its bytes and its region_hash, with the card's version. Read this instead of the whole text, then change one unit with hylla_card_patch, passing that version. A unit inside another, as a paragraph in a list item, comes after it. The orchestrator names any card with card_key; a card-pinned agent reads only its own card."
    )]
    async fn hylla_card_outline_tool(
        &self,
        Parameters(params): Parameters<CardOutlineParams>,
    ) -> Result<Json<CardOutlineOutput>, rmcp::ErrorData> {
        self.run_card_outline(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Changes a board card's text by unit and its links by key.
    #[tool(
        name = "hylla_card_patch",
        description = "Orch-only: changes a board card's Markdown text by unit, and its links by key, in one write, so the whole text and every link need not be sent again. version, from hylla_card_outline or hylla_card_get, is required: a card changed since, even only moved, is refused as drift. Each op names a unit hylla_card_outline gave by unit.region_hash, with unit.lines when two units hold the same text: replace puts text in place of its bytes, insert_after and insert_before put text on new lines beside it, remove takes it out. All ops apply to the text as read. A unit whose text changed is refused as unit-conflict, a hash several units hold without lines as unit-ambiguous. links_add adds links by key, each as hylla_card_edit's links takes it, and refuses a key the card keeps as link-key-taken. links_remove takes out the keys named, refusing one the card does not hold as link-key-unknown; it is the way to drop a link to a card whose work is still open. Every other link stays exactly as stored: a file keeps its pin, a person their id. title, given, renames the card. The maker, a named editor or a session of type orch writing under the name it holds may edit an agent's card. Only the person may edit their own cards. Only the person or an orch writing under its live name claim may edit a system card. Any refusal writes nothing. Every link in the list must be named in the text. Every ./ref/ link in the text must have a key in the list. A write that breaks either rule is refused."
    )]
    async fn hylla_card_patch_tool(
        &self,
        Parameters(params): Parameters<CardPatchParams>,
    ) -> Result<Json<CardStateOutput>, rmcp::ErrorData> {
        self.run_card_patch(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Sets a board card's kind or colour.
    #[tool(
        name = "hylla_card_style",
        description = "Orch-only: sets a board card's kind or colour, each one the board declares; an empty string clears it. Records the change in the card's history (hylla_card_history)."
    )]
    async fn hylla_card_style_tool(
        &self,
        Parameters(params): Parameters<CardStyleParams>,
    ) -> Result<Json<CardStateOutput>, rmcp::ErrorData> {
        self.run_card_style(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Puts a board card under another card, or takes it out.
    #[tool(
        name = "hylla_card_reparent",
        description = "Orch-only: puts a board card under another card, or takes it out from under its parent with parent_card_key \"\". Only the parent link changes: the card keeps its id, text, thread, column and sub-cards, and moving a parent moves no sub-card, except that a move into the queue's moves_into column starts its free sub-cards (hylla_card_move). A card under itself, or under one of its own sub-cards, is refused. A version from the caller's last read refuses a card changed since as drift. Records the change in the card's history (hylla_card_history)."
    )]
    async fn hylla_card_reparent_tool(
        &self,
        Parameters(params): Parameters<CardReparentParams>,
    ) -> Result<Json<CardStateOutput>, rmcp::ErrorData> {
        self.run_card_reparent(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// A board card's stored versions an agent may read.
    #[tool(
        name = "hylla_card_history",
        description = "Orch-only: a board card's stored versions, oldest first, with who wrote each and the write it was made at; and board_changes, the lines recording each move, pin, style, archive or restore, edit, re-parent and recipients change, oldest first, with who made it, its words and its change, which no card or board read carries in the thread. A version whose column is private is left out whole, and withheld counts what this read left out. Privacy is the column's flag read now: a column made public later shows its old versions, and withheld 0 does not mean nothing private was ever written. A line reads as hylla_board_entry_get reads it, so what a private column hid stays hidden."
    )]
    async fn hylla_card_history_tool(
        &self,
        Parameters(params): Parameters<CardHistoryParams>,
    ) -> Result<Json<CardHistoryOutput>, rmcp::ErrorData> {
        self.run_card_history(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// The board's declared columns, kinds, labels and colours.
    #[tool(
        name = "hylla_board_columns",
        description = "Orch-only: the board's declarations, all the person's: columns in order with their words and whether each is hidden, private or asks the developer; the card kinds, entry labels and colours on offer; and whether the Archived lane shows."
    )]
    async fn hylla_board_columns_tool(
        &self,
        Parameters(_params): Parameters<BoardColumnsParams>,
    ) -> Result<Json<BoardColumnsOutput>, rmcp::ErrorData> {
        self.run_board_columns()
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Changes the person's columns with their yes to that exact change.
    #[tool(
        name = "hylla_board_column_change",
        description = "Orch-only: adds, renames, reorders, hides, shows, colours or removes one of the person's board columns, only with their yes: approved_by is the node_id of the person's answer, beginning with \"yes\", to a question (hylla_question_ask) whose text names the action and then each column and new value, in order. One answer approves one change; the change is a line in that question's card's thread. Anything less is refused naming what is missing, with the person's reason when they said no."
    )]
    async fn hylla_board_column_change_tool(
        &self,
        Parameters(params): Parameters<BoardColumnChangeParams>,
    ) -> Result<Json<BoardColumnChangeOutput>, rmcp::ErrorData> {
        self.run_board_column_change(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Attaches files on this machine to a card or to something on it.
    #[tool(
        name = "hylla_card_attach",
        description = "Orch-only: attaches files on this machine to a board card, or to a comment, question, answer or outcome on it. Each file is recorded by absolute path, size, SHA-256 and media type: a file inside the project where it lies, any other as a copy saved in the project's attachments folder. A missing or unreadable file, or a copy that fails, refuses the call before anything is written."
    )]
    async fn hylla_card_attach_tool(
        &self,
        Parameters(params): Parameters<CardAttachParams>,
    ) -> Result<Json<CardAttachOutput>, rmcp::ErrorData> {
        self.run_card_attach(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Deletes a board card with its thread.
    #[tool(
        name = "hylla_card_delete",
        description = "Orch-only: deletes a board card with its comments, questions, answers and outcomes. No board read returns them afterwards; their history stays readable at earlier snapshots. Refused while another card or node points at the card or its thread. Refused as drift when the card changed since the caller read it, or the thread leaves out an entry. Refused by its own code for a version the card never had, or a thread naming an entry twice, naming one not on the card, or empty while the card has entries. The card's board-change lines are no part of its thread: they go with it, named or not. When the board declares a queue, the card's duties are kept, each ended in the queue's finished state, and named in duties_ended."
    )]
    async fn hylla_card_delete_tool(
        &self,
        Parameters(params): Parameters<CardDeleteParams>,
    ) -> Result<Json<CardDeleteOutput>, rmcp::ErrorData> {
        self.run_card_delete(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Plans or executes an orchestrator's declared archive cleanup.
    #[tool(
        name = "hylla_board_purge_archived",
        description = "Orch-only: plans or atomically closes archived board cards and their threads. Explicit keep_authors preserve current or historical card authors; optional keep_commenters preserve thread authors. keep_keys preserve named cards and every target reachable from kept or live cards. dry_run true returns selection and kept reasons without writes. Execution preserves temporal history and journals reversible attachment quarantine moves; it never unlinks file bytes. Retained-file reasons are reported for retry."
    )]
    async fn hylla_board_purge_archived_tool(
        &self,
        Parameters(params): Parameters<ArchivePurgeParams>,
    ) -> Result<Json<ArchivePurgeOutput>, rmcp::ErrorData> {
        self.run_archive_purge(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Writes who owes and does one duty on a card, and its queue place.
    #[tool(
        name = "hylla_assignment_set",
        description = "Orch-only: writes who answers for and who does one duty on a card, its place in the queue, its declared state and what must finish first. A new row requires scope. Every field but scope is replaced by what the write sends; on takeover send owner, assignee, rank and blocked_by again. Omitting blocked_by clears visible blockers. The row alone touches nothing of the card. If the write hands work over, it adds one addressed line, and that line raises the card in its column as any comment does. A new assignee must be a bound session, a person or a writer on the card, and any other name is refused; it is stored as its current name. A blocker still on the board that you cannot see stays, whatever you name; one no longer on the board clears when you leave it out, and the answer counts those. A write that names a stopping state makes the stop yours, so its assignee cannot clear it: an approval is such a hold, and only a name the queue's holds_by matches lifts it, by a later write, and any other writer is refused. A write as a name holds_by matches needs a serve started with --board-channel under that name, and any other serve is refused as holder-not-bound. A question blocker means only wait until answered: any answer ends that wait, approves nothing and lifts no hold. A duty on a card no longer on the board takes only a write that finishes it, by the card's key while you may see the column it last stood in. Where you may not, that key is refused as a key naming nothing, and the queue's holder closes the row by close_handle. A row that cannot be read stops the queue tools until the queue's holder repairs it by repair_row, which can blank a row only a newer build can read. A write over a version that is not the one there is refused as drift. Reassigning started work is your own explicit act: the old assignee's late report is refused and, when the queue declares the assigned event, a line tells them to stop, but nothing proves they stopped."
    )]
    async fn hylla_assignment_set_tool(
        &self,
        Parameters(params): Parameters<AssignmentSetParams>,
    ) -> Result<Json<AssignmentOutput>, rmcp::ErrorData> {
        self.run_assignment_set(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// What this serve's agent does next.
    #[tool(
        name = "hylla_board_next",
        description = "What you do next, by your channel name: the assignment you are on, else the next you may start, else why nothing can be handed to you. A row on a card deleted from a column you may not see is left out, for the queue's holder to close. It reserves nothing, and asking again answers the same until something changes. A line from the queue only points here; this answer is the truth. The board pushes your work to you; call hylla_board_available when you doubt that, or when you have no line yet. A serve pinned to a card has no queue."
    )]
    async fn hylla_board_next_tool(
        &self,
        Parameters(_params): Parameters<BoardNextParams>,
    ) -> Result<Json<BoardNextOutput>, rmcp::ErrorData> {
        self.run_board_next()
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// This serve's agent says it is free.
    #[tool(
        name = "hylla_board_available",
        description = "Says you are free, by your channel name. Answers as hylla_board_next does, leaving out the same rows, and hands your next work over: one addressed line on its card, recorded with the assignment in one write, unless it was handed over already or the board's queue does not declare this event. The board pushes your work to you; call this when you doubt that, or when you have no line yet."
    )]
    async fn hylla_board_available_tool(
        &self,
        Parameters(_params): Parameters<BoardAvailableParams>,
    ) -> Result<Json<BoardNextOutput>, rmcp::ErrorData> {
        self.run_board_available()
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// This serve's agent says where its assignment stands.
    #[tool(
        name = "hylla_assignment_report",
        description = "Says where your assignment stands: a state the board's queue declares, over the version hylla_board_next gave you. Only its current assignee may say, and a row on a card deleted from a column you may not see is refused as one you do not hold. A serve's look or any other write makes a new version, and a report over the old one is refused as drift: read hylla_board_next again. Report the start before the finish: you may start only work that could be handed over now, and finish only work you started with nothing still blocking it. A state that stops the work needs its reason in note, and you can clear only a stop you set yourself. A finishing or stopping state hands your next work over in the same write, and a finish hands over what it released, as the queue declares."
    )]
    async fn hylla_assignment_report_tool(
        &self,
        Parameters(params): Parameters<AssignmentReportParams>,
    ) -> Result<Json<AssignmentOutput>, rmcp::ErrorData> {
        self.run_assignment_report(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Every queue defect the orchestrator can see.
    #[tool(
        name = "hylla_board_holes",
        description = "Orch-only: reads every queue defect the board's declarations and stored facts show, without a cap, and writes nothing to the board. Each row is one named state: unassigned, unowned, unstaffed, no_rank, rank_tied, card_gone, undeclared_state, gone, quiet, no_signal, not_started or queue_name, with its source and who to escalate to. queue_name is a row whose assignee means the name the queue writes as: no line can reach that session, and it blocks no one else, so fix the assignee or the alias; hylla_board_queue shows that name as the row's assignee and does not flag it. What could not be observed goes in unknown_evidence and is never assumed either way: a lock that cannot be read, a platform with no lock read, and activity with no fresh signal all stay unknown. gone, quiet, no_signal, not_started and unknown_evidence speak only of duties on cards in an eligible column. A delivered item is not a received one. A holder is read, never claimed, and a session is gone only when every name it goes by is free. A card in a private column gives no row and no count, nor does a card deleted from a column since removed, though snapshot, the board's write number, moves with every write to either. The one exception is hidden_rows, for the queue's holder on a serve holding that name, and for any other serve empty with hidden_rows_withheld true: one entry for each unfinished row on a deleted card it may not see, with its kind, card_gone_out_of_sight, and a close_handle, and no key, duty, assignee, note or title. Give that handle to hylla_assignment_set to finish the row. Quiet permits escalation only."
    )]
    async fn hylla_board_holes_tool(
        &self,
        Parameters(_params): Parameters<BoardHolesParams>,
    ) -> Result<Json<BoardHolesOutput>, rmcp::ErrorData> {
        self.run_board_holes()
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// The whole queue as the orchestrator can see it.
    #[tool(
        name = "hylla_board_queue",
        description = "Orch-only: reads the whole queue as you may see it, one row per duty, and writes nothing to the board. Two duties on one card are two rows. Set include_scope to true to include each visible row's scope. Each row carries the assignment's id and version, the card's key and exact version as its source pin, duty, owner, assignee, rank, state, the blockers you can see with a count of those you cannot, note, held_by and started_by. card_on_board false means card_version is the last version of a card now gone. Hidden work is neither named nor counted, so even a full read is bounded by your sight and says nothing of duties on private cards or on cards deleted from a column since removed. limit pages the rows: a cut is reported as truncated with next_cursor, which cursor takes for the next page. Every page of one drain reads the board as the first page did, with the same snapshot, so what is written since shows on a new read; a cursor no page gave is refused."
    )]
    async fn hylla_board_queue_tool(
        &self,
        Parameters(params): Parameters<BoardQueueParams>,
    ) -> Result<Json<BoardQueueOutput>, rmcp::ErrorData> {
        self.run_board_queue(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Asks the developer a question on a card.
    #[tool(
        name = "hylla_question_ask",
        description = "Orch-only: asks a question on a card, with a one-line title for notifications, a full explanation, and optional refs to corpus nodes and work nodes. Title and explanation are Markdown, shown rendered. Omitted to asks the developer and pushes to his phone; to, e.g. [\"planner\"], asks each named session over its board channel instead, pushing to his phone only when it names developer too. links ties the text to cards, comments, files and people: give each a key and write [label](./ref/<key>) in the text; a file link attaches the file to the card, pinned to the commit HEAD is at in its folder, so it always shows the lines linked, and whoever opens it in Hylla is asked first whether they trust the file; a person link mentions someone on the card or named in to, by the name they write under, and sends nothing (only to sends); a card may link itself, by the card_id hylla_card_get returns. Every link in the list must be named in the text. Every ./ref/ link in the text must have a key in the list. A write that breaks either rule is refused."
    )]
    async fn hylla_question_ask_tool(
        &self,
        Parameters(params): Parameters<QuestionAskParams>,
    ) -> Result<Json<CardWriteOutput>, rmcp::ErrorData> {
        self.run_question_ask(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Many board writes in one call, checked whole before any lands.
    #[tool(
        name = "hylla_board_batch",
        description = "Orch-only: applies many board writes in order (create, move, archive, unarchive, ask, comment, outcome, attach, edit, ack), each with its single tool's arguments and checks; edit is hylla_card_patch's (version, title, patch, links_add, links_remove) and ack is hylla_card_ack's; a comment notifies the developer as a question does unless its card is archived or its to names other sessions and not him, and escalate true also puts its card back on top of its column. Every item is checked before any is written, so one bad item writes nothing; an edit of a card an earlier item in the batch names is refused as edit-after-batch-item, so put the edit first. Each item gets its own audit row and outcome; a write that fails midway stops the batch and the error lists which items landed. Card text in every item is Markdown, shown rendered. Each item that writes text (create, ask, comment, outcome) takes links, which tie the text to cards, comments, files and people: give each a key and write [label](./ref/<key>) in the text; a file link attaches the file to the card, pinned to the commit HEAD is at in its folder, so it always shows the lines linked, and whoever opens it in Hylla is asked first whether they trust the file; a person link mentions someone on the card or named in to, by the name they write under, and sends nothing (only to sends); a card may link itself, by the card_id hylla_card_get returns. Every link in the list must be named in the text. Every ./ref/ link in the text must have a key in the list. A write that breaks either rule is refused."
    )]
    async fn hylla_board_batch_tool(
        &self,
        Parameters(params): Parameters<BoardBatchParams>,
    ) -> Result<Json<BatchOutput>, rmcp::ErrorData> {
        self.run_board_batch(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Many writes onto the pinned card in one call.
    #[tool(
        name = "hylla_card_batch",
        description = "Adds many comments, questions and outcomes to the pinned kanban card as the pinned agent, in order. Every item is checked before any is written; each gets its own audit row and outcome, and a write that fails midway stops the batch and the error lists which items landed. Card text in every item is Markdown, shown rendered. Each item takes links, which tie the text to cards, comments, files and people: give each a key and write [label](./ref/<key>) in the text; a file link attaches the file to the card, pinned to the commit HEAD is at in its folder, so it always shows the lines linked, and whoever opens it in Hylla is asked first whether they trust the file; a person link mentions someone on the card or named in to, by the name they write under, and sends nothing (only to sends); a card may link itself, by the card_id hylla_card_get returns. Every link in the list must be named in the text. Every ./ref/ link in the text must have a key in the list. A write that breaks either rule is refused."
    )]
    async fn hylla_card_batch_tool(
        &self,
        Parameters(params): Parameters<CardBatchParams>,
    ) -> Result<Json<BatchOutput>, rmcp::ErrorData> {
        self.run_card_batch(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Answers a question, or records a clarifying question as its reply.
    #[tool(
        name = "hylla_question_answer",
        description = "Orch-only: answers a question (one answer each), or with follow_up records a clarifying question linked to it by caused_by; the original stays open. The reply is Markdown, shown rendered. links ties the text to cards, comments, files and people: give each a key and write [label](./ref/<key>) in the text; a file link attaches the file to the card, pinned to the commit HEAD is at in its folder, so it always shows the lines linked, and whoever opens it in Hylla is asked first whether they trust the file; a person link mentions someone on the card or named in to, by the name they write under, and sends nothing (only to sends); a card may link itself, by the card_id hylla_card_get returns. Every link in the list must be named in the text. Every ./ref/ link in the text must have a key in the list. A write that breaks either rule is refused."
    )]
    async fn hylla_question_answer_tool(
        &self,
        Parameters(params): Parameters<QuestionAnswerParams>,
    ) -> Result<Json<ReplyOutput>, rmcp::ErrorData> {
        self.run_question_answer(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
}

#[cfg(test)]
#[path = "card_links_tests.rs"]
mod links_tests;

/// The large board both cost suites below read, loaded once for the crate.
#[cfg(test)]
#[path = "../../../hylla-work/tests/support/big_board.rs"]
mod big_board;

#[cfg(test)]
#[path = "card_source_authority_probe.rs"]
mod source_authority_probe;

/// A card's facts refuse a thread edge left open over no row, but name only the
/// card. A read of that card's thread names the row that is gone, as the read of
/// the whole graph does, and the server log is the one place that id is kept.
/// Every other failure stands as it is. This runs only on a failed read.
async fn thread_fault_named(work: &WorkGraph, error: WorkError, at: Snapshot) -> WorkError {
    let card = match &error {
        WorkError::Corrupt { id, .. } if WorkNodeKind::of_id(id) == Some(WorkNodeKind::Card) => {
            id.clone()
        }
        _ => return error,
    };
    match work.card_thread_head_at(&card, at).await {
        Err(gone @ WorkError::Storage(hylla_storage::StorageError::NodeNotFound { .. })) => gone,
        _ => error,
    }
}

/// How [`HyllaServer::run_board_get`] reads a board with no card named.
#[derive(Clone, Copy)]
enum Route {
    /// The card-scoped read for a small page, the whole-graph read otherwise.
    BySize,
    /// The card-scoped read, whatever the reply holds.
    #[cfg(test)]
    Scoped,
}

/// Measured at 3,500 cards on both board-file formats: one returned card
/// costs the card-scoped read about what four board cards cost the
/// whole-graph read. So the scoped read serves a page of at most a quarter of
/// the cards shown.
const WHOLE_READ_CARDS_PER_SCOPED_CARD: usize = 4;

#[path = "card_board_get_whole.rs"]
mod board_get_whole;

#[path = "card_board_get_named.rs"]
mod board_get_named;

#[path = "card_position.rs"]
mod counted_place;
use counted_place::{CardPlace, Places, lay_decisions, own_columns};

#[cfg(test)]
#[path = "card_board_get_scoped_tests.rs"]
mod board_get_scoped_tests;

#[cfg(test)]
#[path = "card_position_tests.rs"]
mod position_tests;

#[cfg(test)]
#[path = "card_saved_order_tests.rs"]
mod saved_order_tests;

#[cfg(test)]
#[path = "card_read_cost_tests.rs"]
mod read_cost_tests;

#[cfg(test)]
#[path = "card_bulk_read_tests.rs"]
mod bulk_read_tests;

#[cfg(test)]
#[path = "card_queue_tests.rs"]
mod queue_tests;

#[cfg(test)]
#[path = "card_patch_tests.rs"]
mod patch_tests;

#[cfg(test)]
#[path = "card_stack_tests.rs"]
mod stack_tests;

#[cfg(test)]
mod tests {
    use camino::Utf8PathBuf;
    use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};

    use super::*;
    use crate::ScopeBinding;

    /// Each refusal of a queue read has its own code, a caller's bad cursor is
    /// the caller's to fix, and what the board holds wrongly is not.
    #[test]
    fn each_queue_refusal_says_what_it_is() {
        use hylla_work::QueueHolesError as E;
        for (source, code, internal) in [
            (E::QueueAbsent, "queue-absent", true),
            (E::LastPlacementUnknown, "queue-placement-unknown", true),
            (E::LastPlacementMismatch, "queue-placement-mismatch", true),
            (E::EvidenceSnapshotMismatch, "queue-evidence-mismatch", true),
            (E::FutureEvidence, "queue-evidence-future", true),
            (E::MalformedRow, "queue-row-malformed", true),
            (E::CursorInvalid, "cursor-invalid", false),
        ] {
            let refused = CardToolError::queue_read("hylla_board_queue", source);
            assert_eq!(refused.code(), code);
            assert_eq!(refused.is_internal(), internal, "{code}");
        }
    }

    const CARD: &str = "card-a";
    const AGENT: &str = "agent-a";

    async fn work_graph(dir: &tempfile::TempDir) -> WorkGraph {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
        let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
        let work = WorkGraph::open_at(&path, &cascade).await.expect("open");
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Card,
                key: CARD.to_owned(),
                author: Author::new("orchestrator").expect("author"),
                body: "card".to_owned(),
                to: Vec::new(),
            },
            &[],
        )
        .await
        .expect("card");
        work
    }

    #[tokio::test]
    async fn oversized_archived_board_is_refused_and_the_same_session_keeps_serving() {
        use serde_json::json;

        const MAX_FRAME: usize = 16 * 1024 * 1024;
        let dir = tempfile::tempdir().expect("fixture");
        let work = work_graph(&dir).await;
        let cols = hylla_work::DeclaredColumns::new(["running"]).expect("columns");
        let author = Author::new("orchestrator").expect("author");
        // Each body travels in both the text and the structured result.
        for n in 0..128 {
            let card = hylla_work::NewCard {
                key: format!("old-{n}"),
                author: author.clone(),
                title: "Archived".into(),
                column: "running".into(),
                body: "a".repeat(64 * 1024),
                to: Vec::new(),
            };
            let created = work.create_card(card, &cols).await.expect("create");
            work.archive_card(&created, author.clone())
                .await
                .expect("archive");
        }
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        let bound = server(Some(work), None).await.with_settings(settings);
        let (running, mut client) = crate::tests_session_end::serve_fixture(bound, 64 * 1024).await;
        for (id, arguments) in [
            (1, json!({"columns":["running"], "include_archived":true})),
            (2, json!({"card_ids":[CARD]})),
        ] {
            client
                .send(&json!({
                    "jsonrpc":"2.0", "id":id, "method":"tools/call",
                    "params":{"name":"hylla_board_get", "arguments":arguments}
                }))
                .await;
            let (bytes, reply) = client.frame().await.expect("board answered");
            assert_eq!(reply["id"], id);
            assert!(bytes <= MAX_FRAME, "client disconnects at {bytes} bytes");
            if id == 1 {
                let error = &reply["error"];
                assert_eq!(error["data"]["hylla_error"], "board-reply-too-large");
                assert_eq!(error["data"]["max_wire_bytes"], MAX_FRAME);
                assert!(error["data"]["wire_bytes"].as_u64().unwrap() > MAX_FRAME as u64);
                let message = error["message"].as_str().unwrap();
                assert!(message.contains("limit") && message.contains("card_ids"));
            } else {
                assert_eq!(
                    reply["result"]["structuredContent"]["cards"][0]["card_id"],
                    CARD
                );
            }
        }
        drop(client);
        running.waiting().await.expect("serve joined");
    }

    #[tokio::test]
    async fn card_read_bounds_the_encoded_reply_and_keeps_serving() {
        use serde_json::{Value, json};

        const BUDGET: usize = 4096;
        const LARGE: &str = "quote-card";
        let dir = tempfile::tempdir().expect("fixture");
        let work = work_graph(&dir).await;
        // The body alone fits. Escaping it in even one JSON string does not.
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Card,
                key: LARGE.into(),
                author: Author::new("orchestrator").expect("author"),
                body: "\"".repeat(2100),
                to: Vec::new(),
            },
            &[],
        )
        .await
        .expect("quote card");
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        settings
            .setting_set(
                hylla_settings::BOARD_REPLY_KEY,
                &json!({"max_wire_bytes": BUDGET}),
            )
            .await
            .expect("reply settings");
        let bound = server(Some(work), None)
            .await
            .with_settings(settings.clone());
        let (running, mut client) = crate::tests_session_end::serve_fixture(bound, 64 * 1024).await;
        let read = |id: &str, key: &str| {
            json!({
                "jsonrpc": "2.0", "id": id, "method": "tools/call",
                "params": {"name": "hylla_card_get", "arguments": {"card_id": key}}
            })
        };
        let mut card_frame = 0;
        for (id, key) in [("before", CARD), ("oversize", LARGE), ("after", CARD)] {
            client.send(&read(id, key)).await;
            let (bytes, reply) = client.frame().await.expect("card read answered");
            assert_eq!(reply["id"], id);
            assert!(bytes <= BUDGET, "{id}: {bytes} bytes exceeds {BUDGET}");
            if key == LARGE {
                let error = &reply["error"];
                assert!(reply.get("result").is_none() && error["code"].is_i64());
                let details = &error["data"];
                assert_eq!(details["hylla_error"], "board-reply-item-too-large");
                assert_eq!(details["card_id"], LARGE);
                assert_eq!(details["field"], "body");
                assert_eq!(details["max_wire_bytes"], BUDGET);
            } else {
                let text = reply["result"]["content"][0]["text"]
                    .as_str()
                    .expect("card result");
                let card: Value = serde_json::from_str(text).expect("card JSON");
                assert_eq!(card["card_id"], CARD);
                assert_eq!(card["body"], "card");
                card_frame = bytes;
            }
        }

        // The counted length is the frame's real length: a budget of exactly that many
        // bytes serves it, and one byte less refuses it with that count.
        for (id, budget, served) in [
            ("exact", card_frame, true),
            ("under", card_frame - 1, false),
        ] {
            settings
                .setting_set(
                    hylla_settings::BOARD_REPLY_KEY,
                    &json!({"max_wire_bytes": budget}),
                )
                .await
                .expect("reply settings");
            client.send(&read(id, CARD)).await;
            let (bytes, reply) = client.frame().await.expect("card read answered");
            assert_eq!(reply["id"], id);
            if served {
                assert_eq!(bytes, budget, "{reply}");
                assert!(reply.get("result").is_some(), "{reply}");
            } else {
                assert_eq!(
                    reply["error"]["data"]["hylla_error"],
                    "board-reply-too-large"
                );
                assert_eq!(reply["error"]["data"]["wire_bytes"], card_frame);
            }
        }

        // A malformed row refuses the read and names the row.
        settings
            .setting_set(
                hylla_settings::BOARD_REPLY_KEY,
                &json!({"max_wire_byte": BUDGET}),
            )
            .await
            .expect("raw write");
        client.send(&read("malformed", CARD)).await;
        let (_, reply) = client.frame().await.expect("card read answered");
        let message = reply["error"]["message"].as_str().expect("error message");
        assert!(
            message.contains(hylla_settings::BOARD_REPLY_KEY),
            "{message}"
        );
        drop(client);
        running.waiting().await.expect("serve joined");
    }

    #[tokio::test]
    async fn pending_reports_corrupt_projection_without_hiding_unrelated_items() {
        use hylla_model::{ArtifactRef, ChangeSet, Scope, Snapshot, SnapshotWindow};
        use hylla_work::ReceiptStage;

        let dir = tempfile::tempdir().expect("fixture");
        let work = work_graph(&dir).await;
        let card = work.id_for(WorkNodeKind::Card, CARD).expect("card");
        let item = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: "visible-pending".into(),
                    author: Author::new("developer").expect("author"),
                    body: "visible".into(),
                    to: vec!["orchestrator".into()],
                },
                &[(WorkEdgeKind::On, card.clone())],
            )
            .await
            .expect("visible item");
        let hidden = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: "foreign-item".into(),
                    author: Author::new("developer").expect("author"),
                    body: "foreign".into(),
                    to: vec!["someone-else".into()],
                },
                &[(WorkEdgeKind::On, card)],
            )
            .await
            .expect("foreign item");
        let receipt = work
            .record_receipt(
                &hidden.id,
                &Author::new("someone-else").expect("author"),
                ReceiptStage::Received,
            )
            .await
            .expect("receipt");
        let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("scope"));
        let mut row = work
            .storage()
            .get_node(&scope, &receipt.id)
            .await
            .expect("row");
        row.core.content = Some("{".into());
        row.version = SnapshotWindow::open(
            Snapshot::committed(
                work.high_water().await.expect("mark").value() / Snapshot::SCALE + 1,
            )
            .expect("next"),
        );
        work.storage()
            .apply(ChangeSet {
                scope,
                nodes: vec![row],
                edges: vec![],
                evict_file_paths: vec![],
            })
            .await
            .expect("corrupt legacy receipt");
        let bound = server(Some(work), None).await.with_board_channel(
            crate::board_channel::BoardChannel::new(
                std::time::Duration::from_millis(1),
                Author::new("orchestrator").expect("author"),
                None,
            ),
        );
        let logged = super::bulk_read_tests::Logged::default();
        let output = {
            let _in_this_read = tracing::subscriber::set_default(logged.clone());
            bound
                .run_board_pending(BoardPendingParams::default())
                .await
                .expect("unrelated pending stays readable")
        };
        assert!(
            output
                .items
                .iter()
                .any(|entry| entry.item_id == item.id.as_str())
        );
        let lines = logged.0.lock().expect("log").clone();
        super::bulk_read_tests::assert_logged(&lines, receipt.id.as_str());
        let warning = output.receipt_projection_warning.expect("visible warning");
        assert!(
            warning.contains("receipt projection not ready"),
            "{warning}"
        );
        // A session reads this in a successful reply, and the row may be on a
        // card it has no access to.
        assert!(!warning.contains(receipt.id.as_str()), "{warning}");
        assert_eq!(
            warning,
            "receipt projection not ready: board data failed a check; the server log has the detail",
            "a fixed warning holds no reason"
        );
        let work = bound.work_for("hylla_board_pending").expect("work");
        let before = work.reader_payload_row_count().expect("counter");
        for _ in 0..3 {
            let repeated = bound
                .run_board_pending(BoardPendingParams::default())
                .await
                .expect("repeat pending");
            assert_eq!(
                repeated.receipt_projection_warning.as_deref(),
                Some(warning.as_str())
            );
            assert!(
                repeated
                    .items
                    .iter()
                    .any(|entry| entry.item_id == item.id.as_str())
            );
        }
        let read = work.reader_payload_row_count().expect("counter") - before;
        assert!(
            read <= 6,
            "repeated pending must not scan corrupt receipt history: {read}"
        );
    }

    #[tokio::test]
    async fn pending_inventory_and_named_ack_batch_preserve_atomicity() {
        let dir = tempfile::tempdir().expect("fixture");
        let work = work_graph(&dir).await;
        let card = work.id_for(WorkNodeKind::Card, CARD).expect("card");
        let mut ids = Vec::new();
        for index in 0..3 {
            let node = work
                .create(
                    NewWorkNode {
                        kind: WorkNodeKind::Comment,
                        key: format!("pending-{index}"),
                        author: Author::new("developer").expect("author"),
                        body: "pending".into(),
                        to: vec!["orchestrator".into()],
                    },
                    &[(WorkEdgeKind::On, card.clone())],
                )
                .await
                .expect("comment");
            ids.push(node.id);
        }
        let bound = server(Some(work), None).await.with_board_channel(
            crate::board_channel::BoardChannel::new(
                std::time::Duration::from_millis(1),
                Author::new("orchestrator").expect("author"),
                None,
            ),
        );
        let work = bound.work_for("test").expect("work");
        let before = work.high_water().await.expect("before");
        let first = bound
            .run_board_pending(BoardPendingParams {
                limit: Some(2),
                cursor: None,
            })
            .await
            .expect("pending inventory");
        assert_eq!(first.total, Some(3));
        assert_eq!(first.items.len(), 2);
        assert!(first.truncated);
        let next = bound
            .run_board_pending(BoardPendingParams {
                limit: Some(2),
                cursor: first.next_cursor,
            })
            .await
            .expect("next page");
        assert_eq!(next.items.len(), 1);
        assert!(!next.truncated);
        assert_eq!(work.high_water().await.expect("after read"), before);
        let invalid = bound
            .run_card_ack_batch(CardAckBatchParams {
                items: vec![
                    CardAckParams {
                        card_key: CARD.into(),
                        item_id: ids[0].to_string(),
                    },
                    CardAckParams {
                        card_key: CARD.into(),
                        item_id: "missing".into(),
                    },
                ],
            })
            .await;
        assert!(invalid.is_err());
        assert_eq!(work.high_water().await.expect("after refusal"), before);
        let commits = work.cas_commit_count().expect("counter");
        let acked = bound
            .run_card_ack_batch(CardAckBatchParams {
                items: ids
                    .iter()
                    .map(|id| CardAckParams {
                        card_key: CARD.into(),
                        item_id: id.to_string(),
                    })
                    .collect(),
            })
            .await
            .expect("batch ack");
        assert_eq!(acked.len(), 3);
        assert_eq!(work.cas_commit_count().expect("counter") - commits, 1);
        assert!(
            bound
                .run_board_pending(BoardPendingParams::default())
                .await
                .expect("empty")
                .items
                .is_empty()
        );
    }

    /// A page that holds the last item has nothing after it: reporting it as cut would
    /// send the caller to a cursor with nothing behind it, and a shorter last page
    /// could never show that. Both a first page and a resumed page reach this edge.
    #[tokio::test]
    async fn pending_page_of_exactly_limit_items_is_not_truncated() {
        let dir = tempfile::tempdir().expect("fixture");
        let work = work_graph(&dir).await;
        let card = work.id_for(WorkNodeKind::Card, CARD).expect("card");
        let mut ids = Vec::new();
        for index in 0..3 {
            let node = work
                .create(
                    NewWorkNode {
                        kind: WorkNodeKind::Comment,
                        key: format!("exact-{index}"),
                        author: Author::new("developer").expect("author"),
                        body: "pending".into(),
                        to: vec!["orchestrator".into()],
                    },
                    &[(WorkEdgeKind::On, card.clone())],
                )
                .await
                .expect("comment");
            ids.push(node.id.to_string());
        }
        ids.sort();
        let bound = server(Some(work), None).await.with_board_channel(
            crate::board_channel::BoardChannel::new(
                std::time::Duration::from_millis(1),
                Author::new("orchestrator").expect("author"),
                None,
            ),
        );

        let whole = bound
            .run_board_pending(BoardPendingParams {
                limit: Some(3),
                cursor: None,
            })
            .await
            .expect("first page");
        let seen: Vec<_> = whole
            .items
            .iter()
            .map(|item| item.item_id.clone())
            .collect();
        assert_eq!(seen, ids);
        assert!(!whole.truncated, "every pending item is on this page");
        assert_eq!(whole.next_cursor, None);
        assert_eq!(whole.total, Some(3));

        let rest = bound
            .run_board_pending(BoardPendingParams {
                limit: Some(2),
                cursor: Some(ids[0].clone()),
            })
            .await
            .expect("resumed page");
        let seen: Vec<_> = rest.items.iter().map(|item| item.item_id.clone()).collect();
        assert_eq!(seen, ids[1..]);
        assert!(
            !rest.truncated,
            "every item after the cursor is on this page"
        );
        assert_eq!(rest.next_cursor, None);
    }

    #[tokio::test]
    async fn unpinned_alias_ack_refuses_private_and_unaddressed_items_without_receipts() {
        let dir = tempfile::tempdir().expect("fixture");
        let work = work_graph(&dir).await;
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        settings
            .seed_default_board_delivery()
            .await
            .expect("delivery policy");
        settings
            .board_aliases_set(
                &dir.path().join("board-sessions"),
                &hylla_settings::BoardAliases {
                    aliases: [("old-reader".into(), "reader".into())]
                        .into_iter()
                        .collect(),
                },
            )
            .await
            .expect("alias");
        hylla_work::board_columns(&settings).await.expect("columns");
        settings
            .vocab_column_declare("secret", 99)
            .await
            .expect("column");
        settings
            .board_column_set_private("secret", true)
            .await
            .expect("private");
        let columns = hylla_work::DeclaredColumns::new(["backlog", "secret"]).expect("columns");
        let mut items = Vec::new();
        for (key, column, to) in [
            ("visible", "backlog", "old-reader"),
            ("hidden", "secret", "old-reader"),
            ("unaddressed", "backlog", "someone-else"),
        ] {
            let card = work
                .create_card(
                    hylla_work::NewCard {
                        key: key.into(),
                        title: key.into(),
                        body: "body".into(),
                        column: column.into(),
                        author: Author::new("developer").expect("author"),
                        to: Vec::new(),
                    },
                    &columns,
                )
                .await
                .expect("card");
            let item = work
                .create(
                    NewWorkNode {
                        kind: WorkNodeKind::Comment,
                        key: format!("item-{key}"),
                        author: Author::new("developer").expect("author"),
                        body: "payload".into(),
                        to: vec![to.into()],
                    },
                    &[(WorkEdgeKind::On, card.id)],
                )
                .await
                .expect("item");
            items.push((key, item.id));
        }
        let reader = server(Some(work), None)
            .await
            .with_settings(settings)
            .with_board_channel(crate::board_channel::BoardChannel::new(
                std::time::Duration::from_millis(1),
                Author::new("reader").expect("author"),
                None,
            ));
        let work = reader.work_for("test").expect("work");
        let before = work.high_water().await.expect("before");
        let pending = reader
            .run_board_pending(BoardPendingParams::default())
            .await
            .expect("pending");
        assert_eq!(pending.items.len(), 1);
        assert_eq!(pending.items[0].item_id, items[0].1.to_string());
        for (key, id) in &items[1..] {
            let error = reader
                .run_card_ack_batch(CardAckBatchParams {
                    items: vec![
                        CardAckParams {
                            card_key: "visible".into(),
                            item_id: items[0].1.to_string(),
                        },
                        CardAckParams {
                            card_key: (*key).into(),
                            item_id: id.to_string(),
                        },
                    ],
                })
                .await
                .expect_err("refused");
            match *key {
                "hidden" => assert!(matches!(error, CardToolError::CardNotFound { .. })),
                "unaddressed" => assert!(matches!(error, CardToolError::NotAddressed { .. })),
                _ => unreachable!(),
            }
            assert_eq!(work.high_water().await.expect("after"), before);
            let ids: Vec<_> = items.iter().map(|(_, id)| id.clone()).collect();
            assert!(
                work.receipts_of(&ids)
                    .await
                    .expect("receipts")
                    .values()
                    .all(Vec::is_empty)
            );
        }
        let acked = reader
            .run_card_ack_batch(CardAckBatchParams {
                items: vec![CardAckParams {
                    card_key: "visible".into(),
                    item_id: items[0].1.to_string(),
                }],
            })
            .await
            .expect("alias control");
        assert_eq!(acked[0].recipient, "reader");
        assert!(acked[0].written);
    }

    #[tokio::test]
    async fn pending_and_batch_ack_enforce_alias_privacy_and_card_pin() {
        let dir = tempfile::tempdir().expect("fixture");
        let work = work_graph(&dir).await;
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        settings
            .seed_default_board_delivery()
            .await
            .expect("delivery policy");
        settings
            .board_aliases_set(
                &dir.path().join("board-sessions"),
                &hylla_settings::BoardAliases {
                    aliases: [("old-reader".into(), "reader".into())]
                        .into_iter()
                        .collect(),
                },
            )
            .await
            .expect("alias");
        hylla_work::board_columns(&settings).await.expect("columns");
        settings
            .vocab_column_declare("secret", 99)
            .await
            .expect("secret column");
        settings
            .board_column_set_private("secret", true)
            .await
            .expect("private");
        let columns = hylla_work::DeclaredColumns::new(["backlog", "secret"]).expect("columns");
        let mut items = Vec::new();
        for (key, column, to) in [
            ("visible", "backlog", "old-reader"),
            ("hidden", "secret", "reader"),
            ("foreign", "backlog", "reader"),
            ("unaddressed", "backlog", "someone-else"),
        ] {
            let card = work
                .create_card(
                    hylla_work::NewCard {
                        key: key.into(),
                        title: format!("SECRET-{key}"),
                        body: "private payload".into(),
                        column: column.into(),
                        author: Author::new("developer").expect("author"),
                        to: Vec::new(),
                    },
                    &columns,
                )
                .await
                .expect("card");
            let item = work
                .create(
                    NewWorkNode {
                        kind: WorkNodeKind::Comment,
                        key: format!("item-{key}"),
                        author: Author::new("developer").expect("author"),
                        body: "payload".into(),
                        to: vec![to.into()],
                    },
                    &[(WorkEdgeKind::On, card.id)],
                )
                .await
                .expect("item");
            items.push((key, item.id));
        }
        let bound = server(
            Some(work),
            Some(
                CardPin::from_optional_parts(Some("visible".into()), Some("reader".into()))
                    .expect("pin")
                    .expect("bound"),
            ),
        )
        .await
        .with_settings(settings)
        .with_board_channel(crate::board_channel::BoardChannel::new(
            std::time::Duration::from_millis(1),
            Author::new("reader").expect("author"),
            Some("visible".into()),
        ));
        let work = bound.work_for("test").expect("work");
        let pending = bound
            .run_board_pending(BoardPendingParams::default())
            .await
            .expect("pending");
        assert_eq!(pending.items.len(), 1);
        assert_eq!(pending.items[0].item_id, items[0].1.to_string());
        for (key, id) in &items[1..] {
            let before = work.high_water().await.expect("before");
            assert!(
                bound
                    .run_card_ack_batch(CardAckBatchParams {
                        items: vec![
                            CardAckParams {
                                card_key: "visible".into(),
                                item_id: items[0].1.to_string()
                            },
                            CardAckParams {
                                card_key: (*key).into(),
                                item_id: id.to_string()
                            },
                        ]
                    })
                    .await
                    .is_err()
            );
            assert_eq!(work.high_water().await.expect("after"), before);
        }
        let result = bound
            .run_card_ack_batch(CardAckBatchParams {
                items: vec![CardAckParams {
                    card_key: "visible".into(),
                    item_id: items[0].1.to_string(),
                }],
            })
            .await
            .expect("alias ack");
        assert_eq!(result[0].recipient, "reader");
        assert!(
            bound
                .run_board_pending(BoardPendingParams::default())
                .await
                .expect("received")
                .items
                .is_empty()
        );
    }

    /// A cursor resumes after an id compared as text, so pages only join up if each
    /// holds the next ids in ascending order, whichever alias an item was sent to.
    /// Keys run `alias-0 .. alias-11`, so creation order is not id order.
    #[tokio::test]
    async fn pending_keeps_ascending_id_order_across_a_cursor_under_two_aliases() {
        const ITEMS: usize = 12;
        const LIMIT: u32 = 5;

        let dir = tempfile::tempdir().expect("fixture");
        let work = work_graph(&dir).await;
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        settings
            .seed_default_board_delivery()
            .await
            .expect("delivery policy");
        settings
            .board_aliases_set(
                &dir.path().join("board-sessions"),
                &hylla_settings::BoardAliases {
                    aliases: [("old-reader".into(), "reader".into())]
                        .into_iter()
                        .collect(),
                },
            )
            .await
            .expect("alias");
        hylla_work::board_columns(&settings).await.expect("columns");
        let on = work.id_for(WorkNodeKind::Card, CARD).expect("card");
        let mut expected = Vec::new();
        for index in 0..ITEMS {
            let to = if index % 2 == 0 {
                "old-reader"
            } else {
                "reader"
            };
            let item = work
                .create(
                    NewWorkNode {
                        kind: WorkNodeKind::Comment,
                        key: format!("alias-{index}"),
                        author: Author::new("developer").expect("author"),
                        body: "payload".into(),
                        to: vec![to.into()],
                    },
                    &[(WorkEdgeKind::On, on.clone())],
                )
                .await
                .expect("item");
            expected.push(item.id.to_string());
        }
        let creation_order = expected.clone();
        expected.sort();
        assert_ne!(
            creation_order, expected,
            "the fixture must not create items in id order"
        );
        let bound = server(Some(work), None)
            .await
            .with_settings(settings)
            .with_board_channel(crate::board_channel::BoardChannel::new(
                std::time::Duration::from_millis(1),
                Author::new("reader").expect("author"),
                None,
            ));
        let mut cursor = None;
        let mut pages = 0;
        let mut seen = Vec::new();
        loop {
            let page = bound
                .run_board_pending(BoardPendingParams {
                    limit: Some(LIMIT),
                    cursor,
                })
                .await
                .expect("page");
            pages += 1;
            seen.extend(page.items.into_iter().map(|item| item.item_id));
            if !page.truncated {
                break;
            }
            cursor = page.next_cursor;
            assert!(cursor.is_some(), "a truncated page must give a cursor");
        }
        assert!(pages >= 3, "{ITEMS} items at {LIMIT} a page took {pages}");
        assert_eq!(seen, expected, "ascending ids, each once, across the pages");
    }

    #[tokio::test]
    async fn pending_page_hydrates_only_until_eligible_lookahead() {
        let dir = tempfile::tempdir().expect("fixture");
        let work = work_graph(&dir).await;
        let on = work.id_for(WorkNodeKind::Card, CARD).expect("card");
        for index in 0..100 {
            work.create(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: format!("page-{index:03}"),
                    author: Author::new("developer").expect("author"),
                    body: "payload".repeat(100),
                    to: vec!["reader".into()],
                },
                &[(WorkEdgeKind::On, on.clone())],
            )
            .await
            .expect("item");
        }
        let bound = server(Some(work), None).await.with_board_channel(
            crate::board_channel::BoardChannel::new(
                std::time::Duration::from_millis(1),
                Author::new("reader").expect("author"),
                None,
            ),
        );
        let work = bound.work_for("test").expect("work");
        let before = work.reader_payload_row_count().expect("counter");
        let page = bound
            .run_board_pending(BoardPendingParams {
                limit: Some(2),
                cursor: None,
            })
            .await
            .expect("page");
        assert_eq!(page.items.len(), 2);
        assert!(page.truncated);
        let rows = work.reader_payload_row_count().expect("counter") - before;
        assert!(
            rows <= 20,
            "two-item pending page hydrated {rows} payload rows"
        );
        assert_eq!(page.total, None, "early stop must not invent a total");
        for index in 0..5 {
            let id = work
                .id_for(WorkNodeKind::Comment, &format!("page-{index:03}"))
                .expect("id");
            work.record_receipt(
                &id,
                &Author::new("reader").expect("reader"),
                hylla_work::ReceiptStage::Received,
            )
            .await
            .expect("received prefix");
        }
        let mut cursor = None;
        let mut seen = std::collections::BTreeSet::new();
        loop {
            let page = bound
                .run_board_pending(BoardPendingParams {
                    limit: Some(7),
                    cursor,
                })
                .await
                .expect("filtered page");
            for item in &page.items {
                assert!(seen.insert(item.item_id.clone()), "duplicate across pages");
            }
            if !page.truncated {
                break;
            }
            assert_eq!(
                page.items.len(),
                7,
                "filtered candidates must not underfill a page"
            );
            cursor = page.next_cursor;
            assert!(cursor.is_some());
        }
        let expected: std::collections::BTreeSet<_> = (5..100)
            .map(|index| {
                work.id_for(WorkNodeKind::Comment, &format!("page-{index:03}"))
                    .expect("id")
                    .to_string()
            })
            .collect();
        assert_eq!(seen, expected, "cursor pages conserve eligible membership");
    }

    #[tokio::test]
    async fn pending_page_does_not_hydrate_self_authored_prefix() {
        pending_page_rejected_prefix(false).await;
    }

    #[tokio::test]
    async fn pending_page_does_not_hydrate_received_prefix() {
        pending_page_rejected_prefix(true).await;
    }

    async fn pending_page_rejected_prefix(received: bool) {
        let dir = tempfile::tempdir().expect("fixture");
        let work = work_graph(&dir).await;
        let on = work.id_for(WorkNodeKind::Card, CARD).expect("card");
        let mut rejected = Vec::new();
        for index in 0..200 {
            let item = work
                .create(
                    NewWorkNode {
                        kind: WorkNodeKind::Comment,
                        key: format!("prefix-{index:03}"),
                        author: Author::new(if received { "developer" } else { "reader" })
                            .expect("author"),
                        body: "payload".repeat(100),
                        to: vec!["reader".into()],
                    },
                    &[(WorkEdgeKind::On, on.clone())],
                )
                .await
                .expect("prefix item");
            rejected.push(item.id);
        }
        if received {
            work.record_receipts(
                &rejected,
                &Author::new("reader").expect("reader"),
                hylla_work::ReceiptStage::Received,
            )
            .await
            .expect("received prefix");
        }
        let expected = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: "suffix-eligible".into(),
                    author: Author::new("developer").expect("author"),
                    body: "eligible".into(),
                    to: vec!["reader".into()],
                },
                &[(WorkEdgeKind::On, on)],
            )
            .await
            .expect("eligible control");
        let bound = server(Some(work), None).await.with_board_channel(
            crate::board_channel::BoardChannel::new(
                std::time::Duration::from_millis(1),
                Author::new("reader").expect("author"),
                None,
            ),
        );
        let work = bound.work_for("test").expect("work");
        let before = work.reader_payload_row_count().expect("counter");
        let page = bound
            .run_board_pending(BoardPendingParams {
                limit: Some(2),
                cursor: None,
            })
            .await
            .expect("page");
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].item_id, expected.id.to_string());
        let rows = work.reader_payload_row_count().expect("counter") - before;
        // Candidate metadata already validates items; only receipt bodies need full reads.
        let bound = if received { 220 } else { 20 };
        assert!(
            rows <= bound,
            "rejected prefix (received={received}) hydrated {rows} payload rows, bound {bound}"
        );
    }

    #[test]
    fn card_read_timing_reports_exact_counter_differences() {
        assert_eq!(
            card_read_timing_delta((7, 13, 19), (18, 36, 66)),
            (11, 23, 47)
        );
    }

    /// A queue never declared refuses with its own code, rather than reading as
    /// an empty one.
    #[tokio::test]
    async fn an_undeclared_queue_refuses() {
        let dir = tempfile::tempdir().expect("directory");
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        let bound = server(Some(work_graph(&dir).await), None)
            .await
            .with_settings(settings)
            .with_board_channel(crate::board_channel::BoardChannel::new(
                std::time::Duration::from_millis(1),
                Author::new("b-x").expect("author"),
                None,
            ));
        let refused = rmcp::ErrorData::from(bound.run_board_next().await.expect_err("refused"));
        assert_eq!(
            refused.data.expect("typed")["hylla_error"],
            "assignment-invalid"
        );
    }

    #[tokio::test]
    async fn a_name_resolves_among_cards_and_no_other_kind() {
        let dir = tempfile::tempdir().expect("directory");
        let work = work_graph(&dir).await;
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "card-an-unrelated-comment".into(),
                author: Author::new("reviewer").expect("author"),
                body: "not a card".into(),
                to: Vec::new(),
            },
            &[],
        )
        .await
        .expect("noncard");
        let at = work.high_water().await.expect("pin");
        let fact = named_card_facts(&work, "guard", "card-", at, |_| true)
            .await
            .expect("unique card prefix");
        assert_eq!(fact.key, CARD);
    }

    async fn server(work: Option<WorkGraph>, pin: Option<CardPin>) -> HyllaServer {
        let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory()
            .await
            .expect("storage");
        let mut server =
            HyllaServer::new(ScopeBinding::unrestricted(), std::sync::Arc::new(storage))
                .with_notify(hylla_config::NotifyConfig::Disabled);
        if let Some(work) = work {
            server = server.with_work(work);
        }
        if let Some(pin) = pin {
            server = server.with_card_pin(pin);
        }
        server
    }

    fn pin() -> CardPin {
        CardPin::from_optional_parts(Some(CARD.into()), Some(AGENT.into()))
            .expect("pin")
            .expect("bound")
    }

    fn write(card: &str, agent: &str) -> CardWriteParams {
        CardWriteParams {
            card_id: card.into(),
            agent_id: agent.into(),
            body: "b".into(),
            links: Vec::new(),
        }
    }

    /// The served schema of a comment and an outcome offers the card and the
    /// writer by name and requires neither, since which of them a caller owes
    /// depends on whether its serve is pinned; the pin arguments stay declared
    /// so a policy can still pin them.
    #[test]
    fn the_note_schema_offers_card_key_and_author_and_requires_only_the_body() {
        let tools = HyllaServer::combined_tool_router().list_all();
        for (name, extra) in [
            (
                "hylla_card_comment",
                vec!["escalate", "label", "links", "notify", "to"],
            ),
            ("hylla_card_outcome", vec!["label", "links"]),
        ] {
            let tool = tools
                .iter()
                .find(|t| t.name.as_ref() == name)
                .unwrap_or_else(|| panic!("{name} is served"));
            let schema = serde_json::to_value(&*tool.input_schema).expect("schema");
            let mut declared: Vec<&str> = schema["properties"]
                .as_object()
                .expect("properties")
                .keys()
                .map(String::as_str)
                .collect();
            declared.sort_unstable();
            let mut expected = vec!["agent_id", "author", "body", "card_id", "card_key"];
            expected.extend(extra);
            expected.sort_unstable();
            assert_eq!(declared, expected, "{name}: {schema}");
            assert_eq!(
                schema["required"],
                serde_json::json!(["body"]),
                "{name}: {schema}"
            );
            for arg in ["card_key", "author"] {
                assert!(
                    schema["properties"][arg]["description"]
                        .as_str()
                        .is_some_and(|d| d.contains("orchestrator") && d.contains("pinned")),
                    "{name}.{arg} says who owes it: {schema}"
                );
            }
        }
    }

    /// A comment or outcome as lagom delivers it to a pinned serve.
    fn note(card: &str, agent: &str) -> CardNoteParams {
        CardNoteParams {
            card_id: Some(card.into()),
            agent_id: Some(agent.into()),
            body: "b".into(),
            ..CardNoteParams::default()
        }
    }

    /// The reach rule on its own: an agent reaches its pinned card and no
    /// other, and the orchestrator reaches the card it names and must name one.
    #[test]
    fn reach_holds_an_agent_to_its_card_and_makes_the_orchestrator_name_one() {
        const TOOL: &str = "hylla_card_comment";
        let pin = pin();
        let agent = BoardCaller::Agent(&pin);
        assert_eq!(reach(TOOL, agent, None).expect("own card"), CARD);
        assert_eq!(reach(TOOL, agent, Some(CARD)).expect("named own"), CARD);
        let other = reach(TOOL, agent, Some("card-b")).unwrap_err();
        assert!(
            matches!(
                &other,
                CardToolError::CardOutsidePin { tool, card_id, pinned }
                    if *tool == TOOL && card_id == "card-b" && pinned == CARD
            ),
            "{other:?}"
        );

        let orch = BoardCaller::Orchestrator;
        assert_eq!(reach(TOOL, orch, Some("card-b")).expect("named"), "card-b");
        let unnamed = reach(TOOL, orch, None).unwrap_err();
        assert!(
            matches!(unnamed, CardToolError::CardNotNamed { tool } if tool == TOOL),
            "{unnamed:?}"
        );
        assert_eq!(unnamed.code(), "card-not-named");
        assert!(unnamed.to_string().contains("card_key"), "{unnamed}");
    }

    /// A spawn bound by an authority tuple and pinned to no card is not the
    /// orchestrator: naming a card gets it nothing, and nothing is written.
    #[tokio::test]
    async fn an_authority_bound_serve_with_no_card_is_not_the_orchestrator() {
        let dir = tempfile::tempdir().expect("tempdir");
        let bound = authority_bound(work_graph(&dir).await).await;
        let err = bound
            .run_card_note(
                "hylla_card_comment",
                WorkNodeKind::Comment,
                CardNoteParams {
                    card_key: Some(CARD.into()),
                    author: Some("someone".into()),
                    body: "b".into(),
                    ..CardNoteParams::default()
                },
            )
            .await
            .unwrap_err();
        assert!(matches!(err, CardToolError::NotPinned { .. }), "{err:?}");

        let board = server(Some(work_graph_reopen(&dir).await), None)
            .await
            .run_board_get(BoardGetParams {
                limit: None,
                include_archived: false,
                include_threads: Some(true),
                ..BoardGetParams::default()
            })
            .await
            .expect("board");
        assert!(board.cards[0].comments.is_empty(), "{:?}", board.cards);
    }

    /// A board batch's comment, outcome and attach items ask the same reach
    /// question their single tools ask, so a caller the single tool turns away
    /// is turned away item by item, by the single tool's name, with nothing
    /// written. The dispatcher refuses a bound serve the batch before the
    /// handler, so only a direct call shows the handler asking.
    #[tokio::test]
    async fn a_batch_note_or_attach_asks_the_reach_its_single_tool_asks() {
        let dir = tempfile::tempdir().expect("tempdir");
        let bound = authority_bound(work_graph(&dir).await).await;
        let items = [
            (
                "hylla_card_comment",
                BoardBatchItem::Comment {
                    card_key: CARD.into(),
                    body: "b".into(),
                    escalate: false,
                    label: None,
                    notify: None,
                    to: Vec::new(),
                    links: Vec::new(),
                },
            ),
            (
                "hylla_card_outcome",
                BoardBatchItem::Outcome {
                    card_key: CARD.into(),
                    body: "b".into(),
                    label: None,
                    links: Vec::new(),
                },
            ),
            (
                "hylla_card_attach",
                BoardBatchItem::Attach {
                    card_key: CARD.into(),
                    target_id: None,
                    paths: vec!["/nonexistent/never-probed.png".into()],
                },
            ),
        ];
        for (tool, item) in items {
            let err = bound
                .run_board_batch(BoardBatchParams {
                    author: "someone".into(),
                    items: vec![item],
                })
                .await
                .unwrap_err();
            assert!(
                matches!(
                    &err,
                    CardToolError::BatchItem { index: 0, source, .. }
                        if matches!(**source, CardToolError::NotPinned { tool: t } if t == tool)
                ),
                "{tool}: {err:?}"
            );
            let single = bound.reached(tool, Some(CARD)).unwrap_err();
            assert_eq!(err.code(), single.code(), "{tool}: one rule, one answer");
        }

        let board = server(Some(work_graph_reopen(&dir).await), None)
            .await
            .run_board_get(BoardGetParams {
                limit: None,
                include_archived: false,
                include_threads: Some(true),
                ..BoardGetParams::default()
            })
            .await
            .expect("board");
        let card = &board.cards[0];
        assert!(
            card.comments.is_empty() && card.outcomes.is_empty() && card.attachments.is_empty(),
            "{card:?}"
        );
    }

    /// Every write that names a card, by either caller, single or batched.
    fn every_card_write<'s>(
        orch: &'s HyllaServer,
        agent: &'s HyllaServer,
        question_id: &str,
    ) -> Vec<(
        &'static str,
        futures::future::LocalBoxFuture<'s, Result<(), CardToolError>>,
    )> {
        use futures::FutureExt;
        const BY: &str = "orch";
        let note = |card_key: Option<&str>, author: Option<&str>| CardNoteParams {
            card_key: card_key.map(str::to_owned),
            author: author.map(str::to_owned),
            body: "b".into(),
            ..CardNoteParams::default()
        };
        let batch = |item: BoardBatchItem| {
            orch.run_board_batch(BoardBatchParams {
                author: BY.into(),
                items: vec![item],
            })
            .map(|r| r.map(drop))
            .boxed_local()
        };
        let mut calls: Vec<(&'static str, futures::future::LocalBoxFuture<'s, _>)> = vec![
            (
                "hylla_card_comment",
                orch.run_card_note(
                    "hylla_card_comment",
                    WorkNodeKind::Comment,
                    note(Some(CARD), Some(BY)),
                )
                .map(|r| r.map(drop))
                .boxed_local(),
            ),
            (
                "hylla_card_outcome",
                orch.run_card_note(
                    "hylla_card_outcome",
                    WorkNodeKind::Outcome,
                    note(Some(CARD), Some(BY)),
                )
                .map(|r| r.map(drop))
                .boxed_local(),
            ),
            (
                "hylla_card_attach",
                orch.run_card_attach(CardAttachParams {
                    card_key: CARD.into(),
                    target_id: None,
                    author: BY.into(),
                    paths: vec!["/nonexistent/never-probed.png".into()],
                })
                .map(|r| r.map(drop))
                .boxed_local(),
            ),
            (
                "hylla_card_move",
                orch.run_card_move(CardMoveParams {
                    card_key: CARD.into(),
                    author: BY.into(),
                    column: "todo".into(),
                    position: None,
                    ask: None,
                })
                .map(|r| r.map(drop))
                .boxed_local(),
            ),
            (
                "hylla_card_archive",
                orch.run_card_archive(
                    "hylla_card_archive",
                    true,
                    CardArchiveParams {
                        card_key: CARD.into(),
                        author: BY.into(),
                        archive_reach: None,
                    },
                )
                .map(|r| r.map(drop))
                .boxed_local(),
            ),
            (
                "hylla_card_unarchive",
                orch.run_card_archive(
                    "hylla_card_unarchive",
                    false,
                    CardArchiveParams {
                        card_key: CARD.into(),
                        author: BY.into(),
                        archive_reach: None,
                    },
                )
                .map(|r| r.map(drop))
                .boxed_local(),
            ),
            (
                "hylla_card_delete",
                orch.run_card_delete(CardDeleteParams {
                    card_key: CARD.into(),
                    version: uuid::Uuid::nil().to_string(),
                    thread: Vec::new(),
                })
                .map(|r| r.map(drop))
                .boxed_local(),
            ),
            (
                "hylla_question_ask",
                orch.run_question_ask(QuestionAskParams {
                    card_id: CARD.into(),
                    author: BY.into(),
                    title: "t".into(),
                    body: "b".into(),
                    refs: Vec::new(),
                    work_refs: Vec::new(),
                    attachments: Vec::new(),
                    to: Vec::new(),
                    links: Vec::new(),
                })
                .map(|r| r.map(drop))
                .boxed_local(),
            ),
            (
                "hylla_question_answer",
                orch.run_question_answer(QuestionAnswerParams {
                    question_id: question_id.to_owned(),
                    author: BY.into(),
                    body: "b".into(),
                    follow_up: None,
                    links: Vec::new(),
                })
                .map(|r| r.map(drop))
                .boxed_local(),
            ),
            (
                "hylla_card_create",
                orch.run_card_create(CardCreateParams {
                    card_id: Some("child".into()),
                    author: BY.into(),
                    column: "todo".into(),
                    title: "t".into(),
                    body: "b".into(),
                    refs: Vec::new(),
                    work_refs: Vec::new(),
                    parent_card_id: Some(CARD.into()),
                    attachments: Vec::new(),
                    to: Vec::new(),
                    links: Vec::new(),
                    ask: None,
                })
                .map(|r| r.map(drop))
                .boxed_local(),
            ),
            (
                "hylla_card_get",
                agent
                    .run_card_get(CardGetParams {
                        card_id: CARD.into(),
                        ..Default::default()
                    })
                    .map(|r| r.map(drop))
                    .boxed_local(),
            ),
            (
                "hylla_card_ask",
                agent
                    .run_card_ask(write(CARD, AGENT))
                    .map(|r| r.map(drop))
                    .boxed_local(),
            ),
            (
                CARD_BATCH,
                agent
                    .run_card_batch(CardBatchParams {
                        card_id: CARD.into(),
                        agent_id: AGENT.into(),
                        items: vec![CardBatchItem::Comment {
                            body: "b".into(),
                            links: Vec::new(),
                        }],
                    })
                    .map(|r| r.map(drop))
                    .boxed_local(),
            ),
            (
                "hylla_card_comment",
                agent
                    .run_card_note(
                        "hylla_card_comment",
                        WorkNodeKind::Comment,
                        note(None, None),
                    )
                    .map(|r| r.map(drop))
                    .boxed_local(),
            ),
            (
                "hylla_card_outcome",
                agent
                    .run_card_note(
                        "hylla_card_outcome",
                        WorkNodeKind::Outcome,
                        note(Some(CARD), None),
                    )
                    .map(|r| r.map(drop))
                    .boxed_local(),
            ),
        ];
        for item in [
            BoardBatchItem::Create {
                card_key: Some("child".into()),
                column: "todo".into(),
                title: "t".into(),
                body: "b".into(),
                refs: Vec::new(),
                work_refs: Vec::new(),
                parent_card_key: Some(CARD.into()),
                to: Vec::new(),
                links: Vec::new(),
                ask: None,
            },
            BoardBatchItem::Move {
                card_key: CARD.into(),
                column: "todo".into(),
                position: None,
                ask: None,
            },
            BoardBatchItem::Archive {
                card_key: CARD.into(),
            },
            BoardBatchItem::Unarchive {
                card_key: CARD.into(),
            },
            BoardBatchItem::Ask {
                card_key: CARD.into(),
                title: "t".into(),
                body: "b".into(),
                refs: Vec::new(),
                work_refs: Vec::new(),
                to: Vec::new(),
                links: Vec::new(),
            },
            BoardBatchItem::Comment {
                card_key: CARD.into(),
                body: "b".into(),
                escalate: false,
                label: None,
                notify: None,
                to: Vec::new(),
                links: Vec::new(),
            },
            BoardBatchItem::Outcome {
                card_key: CARD.into(),
                body: "b".into(),
                label: None,
                links: Vec::new(),
            },
            BoardBatchItem::Attach {
                card_key: CARD.into(),
                target_id: None,
                paths: vec!["/nonexistent/never-probed.png".into()],
            },
        ] {
            calls.push((item.tool(), batch(item)));
        }
        calls
    }

    /// The refusal a stand-in rule in [`reach`] gives `tool` on [`CARD`],
    /// whether the tool ran alone or as a batch item.
    fn is_stand_in(err: &CardToolError, tool: &str) -> bool {
        match err {
            CardToolError::BatchItem { source, .. } => is_stand_in(source, tool),
            CardToolError::CardOutsidePin {
                tool: t,
                card_id,
                pinned,
            } => *t == tool && card_id == CARD && pinned == reach_stand_in::RULE,
            _ => false,
        }
    }

    /// A rule placed in [`reach`] binds every write that names a card: with
    /// a stand-in refusing one card, every tool and batch item naming it, from
    /// the orchestrator or from an agent pinned to it, is refused by that rule,
    /// by its own name, with nothing written. A tool that skipped [`reach`]
    /// would not be. Refusing another card instead refuses none of them, so the
    /// refusal is the card's and not the call's.
    #[tokio::test]
    async fn a_rule_in_reach_binds_every_card_write_by_name() {
        let orch_dir = tempfile::tempdir().expect("tempdir");
        let work = work_graph(&orch_dir).await;
        let card = work.id_for(WorkNodeKind::Card, CARD).expect("card id");
        let question = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Question,
                    key: "q".into(),
                    author: Author::new("orchestrator").expect("author"),
                    body: "q".into(),
                    to: Vec::new(),
                },
                &[(WorkEdgeKind::On, card)],
            )
            .await
            .expect("question");
        let question_id = question.id.to_string();
        let orch = server(Some(work), None).await;
        let agent_dir = tempfile::tempdir().expect("tempdir");
        let agent = server(Some(work_graph(&agent_dir).await), Some(pin())).await;

        reach_stand_in::refuse(Some(CARD));
        let mut skipped = Vec::new();
        for (tool, call) in every_card_write(&orch, &agent, &question_id) {
            match call.await {
                Err(err) if is_stand_in(&err, tool) => {}
                other => skipped.push(format!("{tool}: {other:?}")),
            }
        }
        assert!(
            skipped.is_empty(),
            "these name the card and skip reach:\n{}",
            skipped.join("\n")
        );
        let thread = orch
            .run_board_get(BoardGetParams {
                limit: None,
                include_archived: true,
                include_threads: Some(true),
                ..BoardGetParams::default()
            })
            .await
            .expect("board");
        let card = thread
            .cards
            .iter()
            .find(|c| c.card_id == CARD)
            .expect("card");
        assert!(
            !card.archived
                && card.comments.is_empty()
                && card.outcomes.is_empty()
                && card.attachments.is_empty()
                && card.questions.len() == 1
                && thread.cards.len() == 1,
            "nothing was written: {thread:?}"
        );

        reach_stand_in::refuse(Some("card-z"));
        for (tool, call) in every_card_write(&orch, &agent, &question_id) {
            if let Err(err) = call.await {
                assert!(!is_stand_in(&err, tool), "{tool}: {err:?}");
            }
        }
        reach_stand_in::refuse(None);
    }

    /// The narrow reads ask [`reach`] too: a rule there refusing a card
    /// hides an entry on it, refuses its child listing by the rule's own
    /// name, and drops it from its parent's listing. Refusing another card
    /// hides nothing, so each refusal is the card's.
    #[tokio::test]
    async fn a_rule_in_reach_binds_the_narrow_reads() {
        const KID: &str = "kid";
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work_graph(&dir).await;
        let card = work.id_for(WorkNodeKind::Card, CARD).expect("card id");
        let by = || Author::new("orchestrator").expect("author");
        let comment = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: "c1".into(),
                    author: by(),
                    body: "the one comment".into(),
                    to: Vec::new(),
                },
                &[(WorkEdgeKind::On, card.clone())],
            )
            .await
            .expect("comment");
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Card,
                key: KID.into(),
                author: by(),
                body: "child".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::ChildOf, card)],
        )
        .await
        .expect("child");
        let orch = server(Some(work), None).await;
        let entry = || {
            orch.run_board_entry_get(BoardEntryGetParams {
                entry_id: comment.id.to_string(),
            })
        };
        let children = |card_key: &str| {
            orch.run_card_children(CardChildrenParams {
                card_key: card_key.into(),
                limit: None,
                cursor: None,
            })
        };

        reach_stand_in::refuse(Some(CARD));
        let hidden = entry().await.unwrap_err();
        assert!(
            matches!(&hidden, CardToolError::EntryNotFound { entry_id, .. } if *entry_id == comment.id.to_string()),
            "{hidden:?}"
        );
        let refused = children(CARD).await.unwrap_err();
        assert!(is_stand_in(&refused, "hylla_card_children"), "{refused:?}");

        reach_stand_in::refuse(Some(KID));
        let listed = children(CARD).await.expect("the parent is reached");
        assert!(
            listed.children.is_empty() && listed.total == 0,
            "{listed:?}"
        );

        reach_stand_in::refuse(Some("card-z"));
        let read = entry().await.expect("nothing refuses this card");
        assert_eq!(read.entry.entry.body, "the one comment");
        assert_eq!(read.card_id, CARD);
        let listed = children(CARD).await.expect("children");
        assert_eq!(listed.total, 1, "{listed:?}");
        assert_eq!(listed.children[0].card_id, KID);
        reach_stand_in::refuse(None);
    }

    /// Attach asks the same reach question a comment does. The dispatcher turns
    /// a bound serve away before the handler, so only a direct call can show the
    /// handler asking: everything else an attach needs is in place here, and the
    /// caller is still refused with nothing recorded.
    #[tokio::test]
    async fn attach_asks_who_is_calling_before_it_records_a_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let files = tempfile::tempdir().expect("files");
        std::fs::create_dir_all(files.path().join(".git")).expect("a repository");
        let png = files.path().join("shot.png");
        std::fs::write(&png, b"\x89PNG\r\n\x1a\nbody").expect("png");
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        settings
            .seed_default_board_delivery()
            .await
            .expect("delivery policy");
        settings
            .seed_default_attachment_limits()
            .await
            .expect("seed limits");
        settings
            .seed_default_attachment_folder()
            .await
            .expect("seed folder");
        let attach = || CardAttachParams {
            card_key: CARD.into(),
            target_id: None,
            author: "someone".into(),
            paths: vec![png.to_str().expect("utf8").into()],
        };

        let err = authority_bound(work_graph(&dir).await)
            .await
            .with_settings(settings.clone())
            .run_card_attach(attach())
            .await
            .unwrap_err();
        assert!(
            matches!(err, CardToolError::NotPinned { tool } if tool == "hylla_card_attach"),
            "{err:?}"
        );

        let orch = server(Some(work_graph_reopen(&dir).await), None)
            .await
            .with_settings(settings)
            .with_working_dir(files.path());
        let attachments_on_card = || async {
            let board = orch
                .run_board_get(BoardGetParams {
                    limit: None,
                    include_archived: false,
                    ..BoardGetParams::default()
                })
                .await
                .expect("board");
            board.cards[0].attachments.len()
        };
        assert_eq!(
            attachments_on_card().await,
            0,
            "the refusal recorded nothing"
        );

        // The same call from the orchestrator lands, so the refusal above was
        // the caller and nothing else about the request.
        orch.run_card_attach(attach()).await.expect("orchestrator");
        assert_eq!(attachments_on_card().await, 1);
    }

    /// A serve bound by an authority tuple and pinned to no card.
    async fn authority_bound(work: WorkGraph) -> HyllaServer {
        let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory()
            .await
            .expect("storage");
        let binding = crate::AuthorityBinding {
            artifact: hylla_model::ArtifactRef::new("github.com/me/foo", "main").expect("ref"),
            version_pin: crate::authority::VersionPin::Latest,
            version_range: None,
            identity: None,
        };
        HyllaServer::new(
            ScopeBinding::unrestricted().with_authority(Some(binding)),
            std::sync::Arc::new(storage),
        )
        .with_work(work)
    }

    #[test]
    fn a_partial_or_blank_pin_is_refused_by_name() {
        assert_eq!(
            CardPin::from_optional_parts(Some(CARD.into()), None),
            Err(CardPinError::Partial {
                missing: "agent_id"
            })
        );
        assert_eq!(
            CardPin::from_optional_parts(None, Some(AGENT.into())),
            Err(CardPinError::Partial { missing: "card_id" })
        );
        assert_eq!(
            CardPin::from_optional_parts(Some(" ".into()), Some(AGENT.into())),
            Err(CardPinError::Blank { field: "card_id" })
        );
        assert_eq!(CardPin::from_optional_parts(None, None), Ok(None));
    }

    #[tokio::test]
    async fn an_unconfigured_work_graph_refuses_naming_the_tool() {
        let server = server(None, Some(pin())).await;
        let err = server
            .run_card_note(
                "hylla_card_outcome",
                WorkNodeKind::Outcome,
                note(CARD, AGENT),
            )
            .await
            .unwrap_err();
        assert!(
            matches!(err, CardToolError::WorkNotConfigured { .. }),
            "{err:?}"
        );
        assert!(err.to_string().contains("hylla_card_outcome"), "{err}");
    }

    #[tokio::test]
    async fn another_agent_is_refused_naming_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let server = server(Some(work_graph(&dir).await), Some(pin())).await;
        let err = server
            .run_card_note(
                "hylla_card_comment",
                WorkNodeKind::Comment,
                note(CARD, "forger"),
            )
            .await
            .unwrap_err();
        assert!(
            matches!(err, CardToolError::AgentOutsidePin { .. }),
            "{err:?}"
        );
        assert!(err.to_string().contains("forger"), "{err}");
    }

    /// Only the orchestrator escalates: a pinned agent asking to is refused
    /// with nothing written.
    #[tokio::test]
    async fn an_agent_cannot_escalate() {
        let dir = tempfile::tempdir().expect("tempdir");
        let server = server(Some(work_graph(&dir).await), Some(pin())).await;
        let err = server
            .run_card_comment(CardCommentParams {
                card_id: Some(CARD.into()),
                agent_id: Some(AGENT.into()),
                body: "look now".into(),
                escalate: true,
                ..CardCommentParams::default()
            })
            .await
            .unwrap_err();
        assert!(
            matches!(err, CardToolError::EscalateOrchOnly { .. }),
            "{err:?}"
        );
        assert_eq!(err.code(), "escalate-forbidden");
        let card = server
            .run_card_get(CardGetParams {
                card_id: CARD.into(),
                include_threads: Some(true),
                ..Default::default()
            })
            .await
            .expect("read");
        assert!(card.comments.is_empty(), "nothing written: {card:?}");
    }

    /// A comment that would tell the developer needs a notify declaration,
    /// checked before anything is written, as a question does. One that says
    /// it notifies no one needs none and carries no push.
    #[tokio::test]
    async fn a_comment_that_notifies_needs_a_sink_and_a_quiet_one_does_not() {
        let dir = tempfile::tempdir().expect("tempdir");
        let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory()
            .await
            .expect("storage");
        let orch = HyllaServer::new(ScopeBinding::unrestricted(), std::sync::Arc::new(storage))
            .with_work(work_graph(&dir).await);
        let comment = |notify: Option<bool>| CardCommentParams {
            card_key: Some(CARD.into()),
            author: Some("orchestrator".into()),
            body: "b".into(),
            notify,
            ..CardCommentParams::default()
        };
        let err = orch.run_card_comment(comment(None)).await.unwrap_err();
        assert!(
            matches!(err, CardToolError::NotifyNotConfigured { .. }),
            "{err:?}"
        );
        let quiet = orch
            .run_card_comment(comment(Some(false)))
            .await
            .expect("a quiet comment lands");
        assert!(quiet.notify.is_none(), "{quiet:?}");
        let card = orch
            .run_card_get(CardGetParams {
                card_id: CARD.into(),
                include_threads: Some(true),
                ..Default::default()
            })
            .await
            .expect("read");
        assert_eq!(
            card.comments.len(),
            1,
            "only the quiet one landed: {card:?}"
        );
    }

    #[tokio::test]
    async fn an_unpinned_serve_refuses_card_writes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let server = server(Some(work_graph(&dir).await), None).await;
        let err = server.run_card_ask(write(CARD, AGENT)).await.unwrap_err();
        assert!(matches!(err, CardToolError::NotPinned { .. }), "{err:?}");
    }

    #[tokio::test]
    async fn outcome_and_question_show_on_the_card_and_the_board() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work_graph(&dir).await;
        let pinned = server(Some(work), Some(pin())).await;
        pinned.run_card_ask(write(CARD, AGENT)).await.expect("ask");
        pinned
            .run_card_note(
                "hylla_card_outcome",
                WorkNodeKind::Outcome,
                note(CARD, AGENT),
            )
            .await
            .expect("outcome");
        let card = pinned
            .run_card_get(CardGetParams {
                card_id: CARD.into(),
                include_threads: Some(true),
                ..Default::default()
            })
            .await
            .expect("get");
        assert_eq!(card.questions.len(), 1);
        assert!(card.questions[0].open);
        assert_eq!(card.outcomes.len(), 1);
        assert_eq!(card.outcomes[0].author, AGENT);

        let refused = pinned
            .run_board_get(BoardGetParams {
                limit: None,
                include_archived: false,
                ..BoardGetParams::default()
            })
            .await
            .unwrap_err();
        assert!(
            matches!(refused, CardToolError::OrchOnly { .. }),
            "{refused:?}"
        );

        let orch = server(Some(work_graph_reopen(&dir).await), None).await;
        let board = orch
            .run_board_get(BoardGetParams {
                limit: None,
                include_archived: false,
                include_threads: Some(true),
                ..BoardGetParams::default()
            })
            .await
            .expect("board");
        assert_eq!(board.cards.len(), 1);
        assert!(!board.truncated);
        let cut = orch
            .run_board_get(BoardGetParams {
                limit: Some(0),
                include_archived: false,
                ..BoardGetParams::default()
            })
            .await
            .expect("limited board");
        assert!(cut.cards.is_empty() && cut.truncated, "a cut is reported");
        assert_eq!(board.cards[0].card_id, CARD);
        assert_eq!(board.cards[0].questions.len(), 1);
    }

    /// A card tied to no run reads back with its title, column and branch; a
    /// run's card carries none of them.
    #[tokio::test]
    async fn a_board_card_shows_its_title_column_and_branch() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work_graph(&dir).await;
        let author = || Author::new("orchestrator").expect("author");
        let cols = hylla_work::DeclaredColumns::new(["todo"]).expect("columns");
        let free = work
            .create_card(
                hylla_work::NewCard {
                    key: "free".into(),
                    author: author(),
                    title: "K-a".into(),
                    column: "todo".into(),
                    body: "notes".into(),
                    to: Vec::new(),
                },
                &cols,
            )
            .await
            .expect("free card");
        work.link_branch(&free, author(), "work/ka")
            .await
            .expect("link");
        let board = server(Some(work), None)
            .await
            .run_board_get(BoardGetParams {
                limit: None,
                include_archived: false,
                ..BoardGetParams::default()
            })
            .await
            .expect("board");
        let [run_card, free] = board.cards.as_slice() else {
            panic!("two cards: {:?}", board.cards);
        };
        assert_eq!(free.card_id, "free");
        assert_eq!(free.title.as_deref(), Some("K-a"));
        assert_eq!(free.column.as_deref(), Some("todo"));
        assert_eq!(free.branch.as_deref(), Some("work/ka"));
        assert_eq!(free.body, "notes");
        let wire = serde_json::to_value(free).expect("json");
        assert_eq!(wire["column"], "todo");

        assert_eq!(run_card.card_id, CARD);
        let wire = serde_json::to_value(run_card).expect("json");
        for field in ["title", "column", "branch"] {
            assert!(wire.get(field).is_none(), "{field}: {wire}");
        }
    }

    #[tokio::test]
    async fn bound_channel_archives_only_its_own_cards() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work_graph(&dir).await;
        let cols = hylla_work::DeclaredColumns::new(["todo"]).expect("columns");
        for (key, name) in [("mine", "planner"), ("theirs", "builder")] {
            work.create_card(
                NewCard {
                    key: key.into(),
                    author: Author::new(name).expect("author"),
                    title: key.into(),
                    column: "todo".into(),
                    body: "body".into(),
                    to: Vec::new(),
                },
                &cols,
            )
            .await
            .expect("card");
        }
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        settings
            .seed_default_board_delivery()
            .await
            .expect("delivery policy");
        let bound = server(Some(work), None)
            .await
            .with_settings(settings)
            .with_board_channel(crate::board_channel::BoardChannel::new(
                std::time::Duration::from_secs(1),
                Author::new("planner").expect("channel author"),
                None,
            ));
        let params = |key: &str, author: &str| CardArchiveParams {
            card_key: key.into(),
            author: author.into(),
            archive_reach: Some(ArchiveReach::Own),
        };
        let err = bound
            .run_card_archive("hylla_card_archive", true, params("theirs", "builder"))
            .await
            .expect_err("a forged writer must not archive another contributor's card");
        assert_eq!(err.code(), "archive-not-owned", "{err:?}");
        assert!(
            !bound
                .existing_card(bound.work_for("test").unwrap(), "test", "theirs")
                .await
                .unwrap()
                .archived,
            "refusal leaves the foreign card unchanged"
        );
        bound
            .run_card_archive("hylla_card_archive", true, params("mine", "planner"))
            .await
            .expect("own card");
        let err = bound
            .run_card_archive("hylla_card_archive", true, params("mine", "builder"))
            .await
            .expect_err("the bound channel cannot forge the archive writer");
        assert_eq!(err.code(), "archive-not-owned", "{err:?}");
        let pinned = bound.with_card_pin(pin());
        assert_eq!(
            pinned
                .run_card_archive("hylla_card_archive", true, params("mine", "planner"))
                .await
                .unwrap_err()
                .code(),
            BOARD_WRITE_FORBIDDEN
        );
        let orch = server(Some(work_graph_reopen(&dir).await), None)
            .await
            .with_settings(hylla_settings::SettingsDb::open_in_memory().await.unwrap());
        orch.run_card_archive(
            "hylla_card_archive",
            true,
            CardArchiveParams {
                card_key: "theirs".into(),
                author: "orchestrator".into(),
                archive_reach: None,
            },
        )
        .await
        .expect("truly unbound orchestrator keeps cross-author archive");
    }

    #[tokio::test]
    async fn a_refused_own_archive_registers_no_author() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work_graph(&dir).await;
        work.create_card(
            NewCard {
                key: "foreign".into(),
                author: Author::new(hylla_work::DEVELOPER).unwrap(),
                title: "Foreign card".into(),
                column: "todo".into(),
                body: "body".into(),
                to: Vec::new(),
            },
            &hylla_work::DeclaredColumns::new(["todo"]).unwrap(),
        )
        .await
        .unwrap();
        let settings = hylla_settings::SettingsDb::open_in_memory().await.unwrap();
        let bound = server(Some(work.with_author_ids(settings.clone())), None)
            .await
            .with_settings(settings.clone())
            .with_board_channel(crate::board_channel::BoardChannel::new(
                std::time::Duration::from_secs(1),
                Author::new("unregistered-builder").unwrap(),
                None,
            ));
        assert!(settings.board_authors().await.unwrap().is_empty());
        let err = bound
            .run_card_archive(
                "hylla_card_archive",
                true,
                CardArchiveParams {
                    card_key: "foreign".into(),
                    author: "unregistered-builder".into(),
                    archive_reach: Some(ArchiveReach::Own),
                },
            )
            .await
            .expect_err("foreign creator must be refused");
        assert_eq!(err.code(), "archive-not-owned", "{err:?}");
        assert!(
            settings.board_authors().await.unwrap().is_empty(),
            "a refused archive must not register its channel author"
        );
    }

    #[tokio::test]
    async fn bound_channel_archive_ownership_uses_stored_ids() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work_graph(&dir).await;
        let cols = hylla_work::DeclaredColumns::new(["todo"]).expect("columns");
        for (key, name, id) in [
            ("renamed", "old-planner", "planner-id"),
            ("reused-name", "planner", "other-id"),
        ] {
            work.create_card(
                NewCard {
                    key: key.into(),
                    author: Author::new(name).unwrap().with_id(id),
                    title: key.into(),
                    column: "todo".into(),
                    body: "body".into(),
                    to: Vec::new(),
                },
                &cols,
            )
            .await
            .expect("card");
        }
        let bound = server(Some(work), None)
            .await
            .with_settings(hylla_settings::SettingsDb::open_in_memory().await.unwrap())
            .with_board_channel(crate::board_channel::BoardChannel::new(
                std::time::Duration::from_secs(1),
                Author::new("planner").unwrap().with_id("planner-id"),
                None,
            ));
        let params = |key: &str| CardArchiveParams {
            card_key: key.into(),
            author: "planner".into(),
            archive_reach: Some(ArchiveReach::Own),
        };
        bound
            .run_card_archive("hylla_card_archive", true, params("renamed"))
            .await
            .expect("the same stored identity owns its earlier name's card");
        assert!(
            bound
                .existing_card(bound.work_for("test").unwrap(), "test", "renamed")
                .await
                .unwrap()
                .archived
        );
        let err = bound
            .run_card_archive("hylla_card_archive", true, params("reused-name"))
            .await
            .expect_err("the same name does not own another stored identity's card");
        assert_eq!(err.code(), "archive-not-owned", "{err:?}");
        assert!(
            !bound
                .existing_card(bound.work_for("test").unwrap(), "test", "reused-name")
                .await
                .unwrap()
                .archived
        );
    }

    /// The default board read leaves an archived card out, including from the
    /// cap; `include_archived` returns it marked. A child names its parent.
    #[tokio::test]
    async fn the_board_hides_archived_cards_unless_asked_and_names_a_parent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work_graph(&dir).await;
        let author = || Author::new("orchestrator").expect("author");
        let cols = hylla_work::DeclaredColumns::new(["todo"]).expect("columns");
        let new = |key: &str| hylla_work::NewCard {
            key: key.into(),
            author: author(),
            title: key.into(),
            column: "todo".into(),
            body: "b".into(),
            to: Vec::new(),
        };
        let parent = work.create_card(new("a-parent"), &cols).await.expect("a");
        let limits = hylla_work::WorkLimits::resolve(&{
            let mut c = Cascade::new();
            c.push(Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).expect("limits"));
            c
        })
        .expect("limits");
        work.create_card_referencing(
            new("b-child"),
            &cols,
            &limits,
            Vec::new(),
            &[],
            Some(&parent.id),
        )
        .await
        .expect("child");
        work.archive_card(&parent, author()).await.expect("archive");
        let orch = server(Some(work), None).await;
        let read = |limit, include_archived| {
            orch.run_board_get(BoardGetParams {
                limit,
                include_archived,
                ..BoardGetParams::default()
            })
        };

        let board = read(None, false).await.expect("board");
        let keys: Vec<&str> = board.cards.iter().map(|c| c.card_id.as_str()).collect();
        assert_eq!(keys, ["b-child", CARD], "archived parent hidden");
        assert_eq!(board.cards[0].parent_card_id.as_deref(), Some("a-parent"));
        assert!(board.cards.iter().all(|c| !c.archived));

        let all = read(None, true).await.expect("all");
        let keys: Vec<&str> = all.cards.iter().map(|c| c.card_id.as_str()).collect();
        assert_eq!(keys, ["a-parent", "b-child", CARD]);
        assert!(all.cards[0].archived);

        let capped = read(Some(2), false).await.expect("capped");
        assert_eq!(capped.cards.len(), 2);
        assert!(!capped.truncated, "an archived card does not spend the cap");
    }

    /// The handler refuses a pinned serve on its own, with no dispatcher in
    /// front of it.
    #[tokio::test]
    async fn orchestrator_board_writes_refuse_a_pinned_serve_in_the_handler() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pinned = server(Some(work_graph(&dir).await), Some(pin())).await;
        let create = pinned
            .run_card_create(CardCreateParams {
                card_id: None,
                author: "orchestrator".into(),
                column: "backlog".into(),
                title: "t".into(),
                body: "b".into(),
                refs: Vec::new(),
                work_refs: Vec::new(),
                parent_card_id: None,
                attachments: Vec::new(),
                to: Vec::new(),
                links: Vec::new(),
                ask: None,
            })
            .await
            .unwrap_err();
        let own_card = || CardArchiveParams {
            card_key: CARD.into(),
            author: AGENT.into(),
            archive_reach: None,
        };
        let moved = pinned
            .run_card_move(CardMoveParams {
                card_key: CARD.into(),
                author: AGENT.into(),
                column: "backlog".into(),
                position: None,
                ask: None,
            })
            .await
            .unwrap_err();
        let archived = pinned
            .run_card_archive("hylla_card_archive", true, own_card())
            .await
            .unwrap_err();
        let unarchived = pinned
            .run_card_archive("hylla_card_unarchive", false, own_card())
            .await
            .unwrap_err();
        let deleted = pinned
            .run_card_delete(CardDeleteParams {
                card_key: CARD.into(),
                version: uuid::Uuid::nil().to_string(),
                thread: Vec::new(),
            })
            .await
            .unwrap_err();
        let ask = pinned
            .run_question_ask(QuestionAskParams {
                card_id: CARD.into(),
                author: "orchestrator".into(),
                title: "q".into(),
                body: "b".into(),
                refs: Vec::new(),
                work_refs: Vec::new(),
                attachments: Vec::new(),
                to: Vec::new(),
                links: Vec::new(),
            })
            .await
            .unwrap_err();
        let answer = pinned
            .run_question_answer(QuestionAnswerParams {
                question_id: "hylla.work@main/question/x".into(),
                author: "orchestrator".into(),
                body: "b".into(),
                follow_up: None,
                links: Vec::new(),
            })
            .await
            .unwrap_err();
        // Even its own card: an agent never archives or moves a card.
        for (err, code) in [
            (create, "settings-admin-forbidden"),
            (moved, BOARD_WRITE_FORBIDDEN),
            (archived, BOARD_WRITE_FORBIDDEN),
            (unarchived, BOARD_WRITE_FORBIDDEN),
            (deleted, BOARD_WRITE_FORBIDDEN),
            (ask, "settings-admin-forbidden"),
            (answer, "settings-admin-forbidden"),
        ] {
            assert!(matches!(err, CardToolError::OrchOnly { .. }), "{err:?}");
            assert_eq!(err.code(), code, "{err:?}");
        }
    }

    /// An agent's file from outside the project, such as a screenshot under a
    /// build volume, is copied into the project's attachments folder and the
    /// card links the copy, never the file where it lay; so it opens with no
    /// "trust this file?" prompt once the project is trusted. With no project
    /// the server works in, the desktop's open project takes it; with neither,
    /// the call is refused and nothing is written.
    #[tokio::test]
    async fn a_file_from_outside_the_project_lands_as_a_copy_inside_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work_graph(&dir).await;
        let cols = hylla_work::DeclaredColumns::new(["todo"]).expect("columns");
        work.create_card(
            hylla_work::NewCard {
                key: "shots".into(),
                author: Author::new("orchestrator").expect("author"),
                title: "shots".into(),
                column: "todo".into(),
                body: "b".into(),
                to: Vec::new(),
            },
            &cols,
        )
        .await
        .expect("card");
        let project = tempfile::tempdir().expect("project");
        let project = std::fs::canonicalize(project.path())
            .expect("real")
            .join("repo");
        std::fs::create_dir_all(project.join(".git")).expect("a repository");
        let elsewhere = tempfile::tempdir().expect("elsewhere");
        let shot = elsewhere.path().join("evidence.png");
        std::fs::write(&shot, b"\x89PNG\r\n\x1a\nelsewhere").expect("png");
        let shot = shot.to_str().expect("utf8").to_owned();
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        settings
            .seed_default_board_delivery()
            .await
            .expect("delivery policy");
        settings
            .seed_default_attachment_limits()
            .await
            .expect("limits");
        settings
            .seed_default_attachment_folder()
            .await
            .expect("folder");
        let attach = || CardAttachParams {
            card_key: "shots".into(),
            target_id: None,
            author: "orchestrator".into(),
            paths: vec![shot.clone()],
        };
        let attachments_on_card = |orch: &HyllaServer| {
            let orch = orch.clone();
            async move {
                orch.run_board_get(BoardGetParams {
                    limit: None,
                    include_archived: false,
                    ..BoardGetParams::default()
                })
                .await
                .expect("board")
                .cards
                .into_iter()
                .find(|c| c.card_id == "shots")
                .expect("the card")
                .attachments
            }
        };

        let nowhere = server(Some(work), None)
            .await
            .with_settings(settings.clone())
            .with_working_dir(elsewhere.path());
        let refused = nowhere.run_card_attach(attach()).await.unwrap_err();
        assert_eq!(refused.code(), "attachment-no-project", "{refused:?}");
        assert!(attachments_on_card(&nowhere).await.is_empty());
        assert!(!project.join(".hylla").exists());

        let working = server(Some(work_graph_reopen(&dir).await), None)
            .await
            .with_settings(settings.clone())
            .with_working_dir(project.join("."));
        let landed = working.run_card_attach(attach()).await.expect("copied in");
        let copy = project.join(".hylla/attachments/evidence.png");
        assert_eq!(landed.attachments[0].path, copy.display().to_string());
        assert_eq!(
            std::fs::read(&copy).expect("the copy"),
            b"\x89PNG\r\n\x1a\nelsewhere"
        );
        assert!(
            std::path::Path::new(&shot).exists(),
            "the original is left where it was"
        );

        settings
            .open_project_set(Some(&project.display().to_string()))
            .await
            .expect("the desktop opens the project");
        let open = server(Some(work_graph_reopen(&dir).await), None)
            .await
            .with_settings(settings.clone());
        let again = open.run_card_attach(attach()).await.expect("copied in");
        assert_eq!(
            again.attachments[0].path,
            project
                .join(".hylla/attachments/evidence (2).png")
                .display()
                .to_string()
        );
        let on_card = attachments_on_card(&open).await;
        assert_eq!(on_card.len(), 2, "{on_card:?}");
        assert!(
            on_card
                .iter()
                .all(|a| a.path.starts_with(&project.display().to_string())),
            "the card links only copies inside the project: {on_card:?}"
        );
    }

    /// Files attach to a card and to a comment on it, show on the board read,
    /// and never to a node on another card; a missing file writes nothing.
    #[tokio::test]
    async fn attach_writes_references_the_board_shows_and_refuses_off_card_targets() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work_graph(&dir).await;
        let cols = hylla_work::DeclaredColumns::new(["todo"]).expect("columns");
        let author = || Author::new("orchestrator").expect("author");
        for key in ["shots", "other"] {
            work.create_card(
                hylla_work::NewCard {
                    key: key.into(),
                    author: author(),
                    title: key.into(),
                    column: "todo".into(),
                    body: "b".into(),
                    to: Vec::new(),
                },
                &cols,
            )
            .await
            .expect("card");
        }
        let comment_on = |card: &str, key: &str| {
            let card = work.id_for(WorkNodeKind::Card, card).expect("id");
            let key = key.to_owned();
            let work = &work;
            async move {
                work.create(
                    NewWorkNode {
                        kind: WorkNodeKind::Comment,
                        key,
                        author: author(),
                        body: "c".into(),
                        to: Vec::new(),
                    },
                    &[(WorkEdgeKind::On, card)],
                )
                .await
                .expect("comment")
            }
        };
        let mine = comment_on("shots", "mine").await;
        let theirs = comment_on("other", "theirs").await;
        // The project the server works in: its files are linked where they lie.
        let files = tempfile::tempdir().expect("files");
        std::fs::create_dir_all(files.path().join(".git")).expect("a repository");
        let png = files.path().join("shot.png");
        std::fs::write(&png, b"\x89PNG\r\n\x1a\nbody").expect("png");
        let png = png.to_str().expect("utf8").to_owned();
        let attach = |target_id: Option<String>, paths: Vec<String>| CardAttachParams {
            card_key: "shots".into(),
            target_id,
            author: "orchestrator".into(),
            paths,
        };
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        settings
            .seed_default_board_delivery()
            .await
            .expect("delivery policy");

        // No declared limit: nothing can size a file before reading it.
        let undeclared = server(Some(work_graph_reopen(&dir).await), None)
            .await
            .with_settings(settings.clone())
            .with_working_dir(files.path())
            .run_card_attach(attach(None, vec![png.clone()]))
            .await
            .unwrap_err();
        assert_eq!(
            undeclared.code(),
            "attachment-limits-undeclared",
            "{undeclared:?}"
        );

        settings
            .seed_default_attachment_limits()
            .await
            .expect("seed limits");
        settings
            .seed_default_attachment_folder()
            .await
            .expect("seed folder");
        let orch = server(Some(work), None)
            .await
            .with_settings(settings.clone())
            .with_working_dir(files.path());

        let on_card = orch
            .run_card_attach(attach(None, vec![png.clone()]))
            .await
            .expect("attach to card");
        assert_eq!(on_card.attachments[0].media_type, "image/png");
        orch.run_card_attach(attach(Some(mine.id.to_string()), vec![png.clone()]))
            .await
            .expect("attach to comment");

        let off = orch
            .run_card_attach(attach(Some(theirs.id.to_string()), vec![png.clone()]))
            .await
            .unwrap_err();
        assert_eq!(off.code(), "attachment-target-invalid", "{off:?}");

        let missing = files.path().join("gone.png");
        let bad = orch
            .run_card_attach(attach(
                None,
                vec![png.clone(), missing.to_str().expect("utf8").into()],
            ))
            .await
            .unwrap_err();
        assert_eq!(bad.code(), "attachment-invalid", "{bad:?}");
        assert!(bad.to_string().contains("gone.png"), "{bad}");

        let board = orch
            .run_board_get(BoardGetParams {
                limit: None,
                include_archived: false,
                include_threads: Some(true),
                ..BoardGetParams::default()
            })
            .await
            .expect("board");
        let shots = board
            .cards
            .iter()
            .find(|c| c.card_id == "shots")
            .expect("card");
        assert_eq!(
            shots.attachments.len(),
            1,
            "the refused call wrote nothing: {:?}",
            shots.attachments
        );
        assert_eq!(shots.comments[0].attachments.len(), 1);
        assert_eq!(shots.attachments[0].path, on_card.attachments[0].path);

        let env = files.path().join(".env");
        std::fs::write(&env, "KEY=secret").expect("env");
        let secret = orch
            .run_card_attach(attach(None, vec![env.to_str().expect("utf8").into()]))
            .await
            .unwrap_err();
        assert_eq!(secret.code(), "attachment-invalid", "{secret:?}");
        assert!(secret.to_string().contains(".env file"), "{secret}");

        settings
            .attachment_limits_set(&hylla_settings::AttachmentLimits {
                max_bytes: std::num::NonZeroU64::new(4).expect("non-zero"),
            })
            .await
            .expect("lower the limit");
        let big = orch
            .run_card_attach(attach(None, vec![png.clone()]))
            .await
            .unwrap_err();
        assert_eq!(big.code(), "attachment-too-large", "{big:?}");

        let pinned = server(Some(work_graph_reopen(&dir).await), Some(pin())).await;
        let refused = pinned
            .run_card_attach(attach(None, vec![png]))
            .await
            .unwrap_err();
        assert!(
            matches!(refused, CardToolError::OrchOnly { .. }),
            "{refused:?}"
        );
    }

    #[tokio::test]
    async fn archive_purge_dry_run_preserves_rows_and_pinned_callers_are_refused() {
        let dir = tempfile::tempdir().expect("fixture");
        let work = work_graph(&dir).await;
        let author = || Author::new("orchestrator").expect("author");
        let columns = hylla_work::DeclaredColumns::new(["todo"]).expect("columns");
        let made = work
            .create_card(
                hylla_work::NewCard {
                    key: "purge-target".into(),
                    author: author(),
                    title: "Target".into(),
                    column: "todo".into(),
                    body: "fixture".into(),
                    to: Vec::new(),
                },
                &columns,
            )
            .await
            .expect("card");
        work.archive_card(&made, author()).await.expect("archive");
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "human-purge-comment".into(),
                author: Author::new("developer").expect("author"),
                body: "Participation is not card ownership.".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, made.id.clone())],
        )
        .await
        .expect("comment");
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        settings
            .seed_default_archive_purge()
            .await
            .expect("purge declaration");
        let orch = server(Some(work), None).await.with_settings(settings);
        let wire = serde_json::json!({
            "keep_authors": ["developer"],
            "keep_keys": [],
            "dry_run": true,
            "project": dir.path().to_string_lossy(),
        });
        let params = || {
            serde_json::from_value::<ArchivePurgeParams>(wire.clone()).expect("omitted commenters")
        };
        assert!(params().keep_commenters.is_empty());
        let mut malformed = wire.clone();
        malformed["keep_commenters"] = serde_json::Value::Null;
        assert!(serde_json::from_value::<ArchivePurgeParams>(malformed).is_err());
        reach_stand_in::refuse(Some("purge-target"));
        let refusal = orch
            .run_archive_purge(params())
            .await
            .expect_err("planned key asks reach");
        assert!(
            matches!(&refusal, CardToolError::CardOutsidePin { tool, card_id, pinned }
            if *tool == "hylla_board_purge_archived" && card_id == "purge-target" && pinned == reach_stand_in::RULE),
            "{refusal:?}"
        );
        reach_stand_in::refuse(None);
        let plan = orch.run_archive_purge(params()).await.expect("dry run");
        assert_eq!(
            plan.plan["delete_keys"],
            serde_json::json!(["purge-target"])
        );
        let mut explicit = wire.clone();
        explicit["keep_commenters"] = serde_json::json!(["developer"]);
        let with_commenter =
            serde_json::from_value::<ArchivePurgeParams>(explicit).expect("explicit commenters");
        let preserved = orch
            .run_archive_purge(with_commenter)
            .await
            .expect("commenter plan");
        assert_eq!(preserved.plan["delete_keys"], serde_json::json!([]));
        let mut empty = params();
        empty.keep_authors.clear();
        let empty_error = orch
            .run_archive_purge(empty)
            .await
            .expect_err("protected author required");
        assert!(
            empty_error
                .to_string()
                .contains("at least one protected author")
        );
        let mut missing = params();
        missing.dry_run = false;
        let missing_error = orch
            .run_archive_purge(missing)
            .await
            .expect_err("selection is required");
        assert!(
            missing_error
                .to_string()
                .contains("reviewed selection is missing or changed")
        );
        let mut wrong = params();
        wrong.dry_run = false;
        wrong.expected_selection = Some("wrong".into());
        let mismatch = orch
            .run_archive_purge(wrong)
            .await
            .expect_err("reviewed selection required");
        assert!(
            mismatch
                .to_string()
                .contains("reviewed selection is missing or changed")
        );
        orch.work_for("hylla_board_purge_archived")
            .expect("work")
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::AttachmentCleanup,
                    key: "malformed-cleanup-fixture".into(),
                    author: Author::new("orch").expect("author"),
                    body: "not JSON".into(),
                    to: Vec::new(),
                },
                &[],
            )
            .await
            .expect("post-commit cleanup failure fixture");
        let mut execute = params();
        execute.dry_run = false;
        execute.expected_selection =
            Some(plan.plan["selection_hash"].as_str().expect("hash").into());
        let result = orch
            .run_archive_purge(execute)
            .await
            .expect("reviewed execute");
        assert_eq!(result.closed.expect("close result")["cards_closed"], 1);
        assert!(result.cleanup.is_none());
        assert!(
            result
                .cleanup_error
                .expect("cleanup error remains visible")
                .contains("attachment cleanup journal")
        );
        let again = work_graph_reopen(&dir).await;
        assert!(again.node(&made.id).await.is_err());
        let pinned = server(Some(again), Some(pin())).await;
        let refusal = pinned
            .run_archive_purge(params())
            .await
            .expect_err("orch only");
        assert!(
            matches!(refusal, CardToolError::OrchOnly { .. }),
            "{refusal:?}"
        );
    }

    #[tokio::test]
    async fn archive_purge_never_exposes_private_column_cards() {
        let dir = tempfile::tempdir().expect("fixture");
        let work = work_graph(&dir).await;
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        settings
            .board_column_set_private("drafts", true)
            .await
            .expect("private column");
        let columns = hylla_work::DeclaredColumns::new(["drafts"]).expect("columns");
        let made = work
            .create_card(
                hylla_work::NewCard {
                    key: "never-expose-private-key".into(),
                    author: Author::new("orch").expect("author"),
                    title: "Private".into(),
                    column: "drafts".into(),
                    body: "private words".into(),
                    to: Vec::new(),
                },
                &columns,
            )
            .await
            .expect("private card");
        work.archive_card(&made, Author::new("orch").expect("author"))
            .await
            .expect("archive");
        settings
            .seed_default_archive_purge()
            .await
            .expect("purge declaration");
        let orch = server(Some(work), None).await.with_settings(settings);
        let output = orch
            .run_archive_purge(ArchivePurgeParams {
                keep_authors: vec!["developer".into()],
                keep_commenters: Vec::new(),
                keep_keys: Vec::new(),
                dry_run: true,
                expected_selection: None,
                project: dir.path().to_string_lossy().into_owned(),
            })
            .await
            .expect("private-safe dry run");
        assert_eq!(output.plan["delete_keys"], serde_json::json!([]));
        assert_eq!(output.plan["kept"], serde_json::json!([]));
        assert!(
            !serde_json::to_string(&output)
                .expect("wire output")
                .contains("never-expose-private-key")
        );
    }

    /// Delete takes the card and its thread off every board read, archived
    /// ones included; a second delete finds no card.
    #[tokio::test]
    async fn delete_takes_a_card_and_its_thread_off_the_board() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work_graph(&dir).await;
        let author = || Author::new("orchestrator").expect("author");
        let cols = hylla_work::DeclaredColumns::new(["todo"]).expect("columns");
        let gone = work
            .create_card(
                hylla_work::NewCard {
                    key: "gone".into(),
                    author: author(),
                    title: "Gone".into(),
                    column: "todo".into(),
                    body: "b".into(),
                    to: Vec::new(),
                },
                &cols,
            )
            .await
            .expect("card");
        let remark = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: "gone-remark".into(),
                    author: author(),
                    body: "r".into(),
                    to: Vec::new(),
                },
                &[(WorkEdgeKind::On, gone.id.clone())],
            )
            .await
            .expect("comment");
        let gone = work.archive_card(&gone, author()).await.expect("archive");
        let orch = server(Some(work), None).await;

        let out = orch
            .run_card_delete(CardDeleteParams {
                card_key: "gone".into(),
                version: gone.uuid.to_string(),
                thread: vec![remark.id.to_string()],
            })
            .await
            .expect("delete");
        assert_eq!(out.card_id, "gone");
        assert_eq!(out.node_id, gone.id.to_string());
        assert_eq!(out.nodes_closed.len(), 2, "{:?}", out.nodes_closed);
        assert_eq!(out.edges_closed, 1);

        let all = orch
            .run_board_get(BoardGetParams {
                limit: None,
                include_archived: true,
                ..BoardGetParams::default()
            })
            .await
            .expect("board");
        let keys: Vec<&str> = all.cards.iter().map(|c| c.card_id.as_str()).collect();
        assert_eq!(keys, [CARD], "the deleted card is on no board read");

        let again = orch
            .run_card_delete(CardDeleteParams {
                card_key: "gone".into(),
                version: gone.uuid.to_string(),
                thread: vec![remark.id.to_string()],
            })
            .await
            .unwrap_err();
        assert_eq!(again.code(), "card-not-found", "{again:?}");
    }

    /// An agent deletes only what it read, and nothing closes otherwise. A comment
    /// landing since its read and a card changed since refuse as drift. A thread
    /// entry that never existed or an empty thread, with no one else writing, is
    /// wrong in what was sent and says so.
    #[tokio::test]
    async fn delete_refuses_a_card_or_thread_changed_since_it_was_read() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work_graph(&dir).await;
        let author = || Author::new("orchestrator").expect("author");
        let cols = hylla_work::DeclaredColumns::new(["todo", "done"]).expect("columns");
        let read = work
            .create_card(
                hylla_work::NewCard {
                    key: "held".into(),
                    author: author(),
                    title: "Held".into(),
                    column: "todo".into(),
                    body: "b".into(),
                    to: Vec::new(),
                },
                &cols,
            )
            .await
            .expect("card");
        let unseen = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: "held-remark".into(),
                    author: Author::new("developer").expect("author"),
                    body: "the developer's remark, never read by the agent".into(),
                    to: Vec::new(),
                },
                &[(WorkEdgeKind::On, read.id.clone())],
            )
            .await
            .expect("remark");
        let orch = server(Some(work), None).await;
        let delete = |version: String, thread: Vec<String>| {
            orch.run_card_delete(CardDeleteParams {
                card_key: "held".into(),
                version,
                thread,
            })
        };

        let blind = delete(read.uuid.to_string(), Vec::new()).await.unwrap_err();
        let phantom = delete(
            read.uuid.to_string(),
            vec![
                unseen.id.to_string(),
                "hylla.work@main/comment/phantom".into(),
            ],
        )
        .await
        .unwrap_err();
        // No one wrote between the read and either of these, so neither says that
        // another writer did.
        for not_as_read in [&blind, &phantom] {
            assert_eq!(not_as_read.code(), "thread-not-as-read", "{not_as_read:?}");
            assert_eq!(
                not_as_read.to_string(),
                "`hylla_card_delete` refused: the thread given is not the thread as read"
            );
        }
        // Reading again helps neither of these, so each says what is wrong with
        // what was sent and neither says the fixed sentence.
        let garbled = delete("not-a-version".into(), vec![unseen.id.to_string()])
            .await
            .unwrap_err();
        assert_eq!(garbled.code(), "version-unknown", "{garbled:?}");
        assert_eq!(
            garbled.to_string(),
            "`hylla_card_delete` refused: \"not-a-version\" is no version this node ever had"
        );
        let doubled = delete(
            read.uuid.to_string(),
            vec![unseen.id.to_string(), unseen.id.to_string()],
        )
        .await
        .unwrap_err();
        assert_eq!(doubled.code(), "thread-entry-repeated", "{doubled:?}");
        assert_eq!(
            doubled.to_string(),
            "`hylla_card_delete` refused: the thread given names one entry twice, so it is not \
             the thread as read"
        );
        let work = orch.work_graph().expect("work graph");
        let rival = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: "held-rival".into(),
                    author: Author::new("developer").expect("author"),
                    body: "landed after the agent's read".into(),
                    to: Vec::new(),
                },
                &[(WorkEdgeKind::On, read.id.clone())],
            )
            .await
            .expect("rival");
        let raced = delete(read.uuid.to_string(), vec![unseen.id.to_string()])
            .await
            .unwrap_err();
        let moved = work
            .move_card(&read, author(), "done", &cols)
            .await
            .expect("move");
        let stale = delete(
            read.uuid.to_string(),
            vec![unseen.id.to_string(), rival.id.to_string()],
        )
        .await
        .unwrap_err();
        for err in [&raced, &stale] {
            assert_eq!(err.code(), "drift", "{err:?}");
            // An agent reads the one fixed sentence: never what changed, the row
            // or its version, and never the person's plain words.
            assert_eq!(
                err.to_string(),
                "`hylla_card_delete` refused: another writer changed it first"
            );
        }
        assert_eq!(
            work.node(&unseen.id)
                .await
                .expect("the remark is still open")
                .id,
            unseen.id
        );

        delete(
            moved.uuid.to_string(),
            vec![unseen.id.to_string(), rival.id.to_string()],
        )
        .await
        .expect("the card as read, with the thread as read, deletes");
    }

    /// The whole wire reply of a delete refused with the given code and words.
    fn delete_wire(code: &str, words: &str) -> serde_json::Value {
        serde_json::json!({
            "code": rmcp::model::ErrorCode::INVALID_PARAMS,
            "message": format!("`hylla_card_delete` refused: {words}"),
            "data": { "hylla_error": code },
        })
    }

    /// Named limit: a card read with no entries, a comment landing since, and the empty thread as
    /// read look the same as a caller sending none. A real race reads the thread's words, because
    /// nothing tells the two apart.
    #[tokio::test]
    async fn an_empty_thread_as_read_with_a_comment_landed_since_reads_not_as_read_limit() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work_graph(&dir).await;
        let cols = hylla_work::DeclaredColumns::new(["todo"]).expect("columns");
        let read = work
            .create_card(
                hylla_work::NewCard {
                    key: "quiet".into(),
                    author: Author::new("orchestrator").expect("author"),
                    title: "Quiet".into(),
                    column: "todo".into(),
                    body: "b".into(),
                    to: Vec::new(),
                },
                &cols,
            )
            .await
            .expect("card");
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "quiet-landed".into(),
                author: Author::new("developer").expect("author"),
                body: "landed after the agent's read of no entries".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, read.id.clone())],
        )
        .await
        .expect("comment");
        let orch = server(Some(work), None).await;

        let refused = orch
            .run_card_delete(CardDeleteParams {
                card_key: "quiet".into(),
                version: read.uuid.to_string(),
                thread: Vec::new(),
            })
            .await
            .unwrap_err();
        assert_eq!(
            serde_json::to_value(rmcp::ErrorData::from(refused)).expect("wire json"),
            delete_wire(
                "thread-not-as-read",
                "the thread given is not the thread as read"
            )
        );
    }

    /// Named limit: a thread leaving out an entry, with no rival writing, looks the same as a
    /// comment landing since the read. It reads the fixed drift sentence, though no other writer
    /// did anything, because nothing tells the two apart.
    #[tokio::test]
    async fn a_thread_leaving_out_an_entry_with_no_rival_reads_the_drift_sentence_limit() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work_graph(&dir).await;
        let author = || Author::new("orchestrator").expect("author");
        let cols = hylla_work::DeclaredColumns::new(["todo"]).expect("columns");
        let read = work
            .create_card(
                hylla_work::NewCard {
                    key: "short".into(),
                    author: author(),
                    title: "Short".into(),
                    column: "todo".into(),
                    body: "b".into(),
                    to: Vec::new(),
                },
                &cols,
            )
            .await
            .expect("card");
        let mut entries = Vec::new();
        for key in ["short-given", "short-left-out"] {
            let entry = work
                .create(
                    NewWorkNode {
                        kind: WorkNodeKind::Comment,
                        key: key.into(),
                        author: author(),
                        body: "there before the read".into(),
                        to: Vec::new(),
                    },
                    &[(WorkEdgeKind::On, read.id.clone())],
                )
                .await
                .expect("comment");
            entries.push(entry.id.to_string());
        }
        let orch = server(Some(work), None).await;

        let refused = orch
            .run_card_delete(CardDeleteParams {
                card_key: "short".into(),
                version: read.uuid.to_string(),
                thread: vec![entries[0].clone()],
            })
            .await
            .unwrap_err();
        assert_eq!(
            serde_json::to_value(rmcp::ErrorData::from(refused)).expect("wire json"),
            delete_wire("drift", "another writer changed it first")
        );
    }

    /// A card something else points at is refused by name, with the node it
    /// would have closed.
    #[tokio::test]
    async fn delete_refuses_a_card_still_pointed_at() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work_graph(&dir).await;
        let author = || Author::new("orchestrator").expect("author");
        let cols = hylla_work::DeclaredColumns::new(["todo"]).expect("columns");
        let limits = hylla_work::WorkLimits::resolve(&{
            let mut c = Cascade::new();
            c.push(Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).expect("limits"));
            c
        })
        .expect("limits");
        let new = |key: &str| hylla_work::NewCard {
            key: key.into(),
            author: author(),
            title: key.into(),
            column: "todo".into(),
            body: "b".into(),
            to: Vec::new(),
        };
        let parent = work
            .create_card(new("parent"), &cols)
            .await
            .expect("parent");
        work.create_card_referencing(
            new("child"),
            &cols,
            &limits,
            Vec::new(),
            &[],
            Some(&parent.id),
        )
        .await
        .expect("child");
        let orch = server(Some(work), None).await;

        let err = orch
            .run_card_delete(CardDeleteParams {
                card_key: "parent".into(),
                version: parent.uuid.to_string(),
                thread: Vec::new(),
            })
            .await
            .unwrap_err();
        assert_eq!(err.code(), "still-referenced", "{err:?}");
        let wire = rmcp::ErrorData::from(err);
        assert_eq!(wire.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        assert_eq!(
            wire.data.expect("data")["node"],
            parent.id.to_string(),
            "the refusal names the node it would have closed"
        );
    }

    /// An orchestrator serve with columns, limits and a disabled push declared.
    async fn board_server(dir: &tempfile::TempDir) -> HyllaServer {
        let layer = |toml| {
            let mut cascade = Cascade::new();
            cascade.push(Layer::defaults(toml).expect("shipped definition"));
            cascade
        };
        let limits =
            WorkLimits::resolve(&layer(hylla_config::WORK_LIMITS_DEFAULTS_TOML)).expect("limits");
        let notify =
            hylla_config::resolve_notify_config(&layer(hylla_config::NOTIFY_DEFAULTS_TOML))
                .expect("notify");
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        settings
            .seed_default_board_delivery()
            .await
            .expect("delivery policy");
        server(Some(work_graph(dir).await), None)
            .await
            .with_settings(settings)
            .with_work_limits(limits)
            .with_notify(notify)
    }

    const PHONE_TOKEN: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    /// An orchestrator serve that pushes to one registered phone, with phone
    /// notices on, over a stand-in for Apple's host whose log shows every
    /// push on the wire.
    pub(super) async fn phone_server(
        dir: &tempfile::TempDir,
    ) -> (HyllaServer, hylla_test_support::apns_server::Log) {
        use hylla_test_support::apns_server;

        let key_path = dir.path().join("AuthKey_TEST.p8");
        std::fs::write(&key_path, apns_server::SIGNING_KEY_P8).expect("key");
        let (team, kid, key) = (
            "CARD_PUSH_TEST_TEAM",
            "CARD_PUSH_TEST_KID",
            "CARD_PUSH_TEST_KEY",
        );
        // SAFETY: nextest runs each test in its own process, and only this
        // helper names these variables, always with the same values.
        unsafe {
            std::env::set_var(team, "TEAMID1234");
            std::env::set_var(kid, "KEYID56789");
            std::env::set_var(key, &key_path);
        }
        let mut cascade = Cascade::new();
        cascade.push(
            Layer::defaults(&format!(
                "[notify]\nenabled = true\nkind = \"apns\"\napns_topic = \"io.hylla.mobile\"\n\
                 apns_team_id_env_var = \"{team}\"\napns_key_id_env_var = \"{kid}\"\n\
                 apns_key_path_env_var = \"{key}\"\ntimeout_ms = 5000\nconnect_timeout_ms = 5000\n"
            ))
            .expect("declaration"),
        );
        let notify = hylla_config::resolve_notify_config(&cascade).expect("notify");
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).expect("limits"));
        let limits = WorkLimits::resolve(&cascade).expect("limits");
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        settings
            .seed_default_board_delivery()
            .await
            .expect("delivery policy");
        let mut notices = hylla_settings::shipped_notices().expect("shipped");
        notices.phone.question = true;
        settings.notices_set(&notices).await.expect("notices");
        settings
            .apns_device_set(
                "phone-1",
                PHONE_TOKEN,
                hylla_settings::ApnsEnvironment::Production,
                None,
            )
            .await
            .expect("register");
        let (base, log) = apns_server::spawn_apns(apns_server::accept_all());
        let base = url::Url::parse(&base).expect("base");
        let sender = hylla_notify::apns::ApnsSender::new(
            hylla_notify::apns::ApnsEndpoints::trusting(base.clone(), base, apns_server::CA_PEM)
                .expect("roots"),
        );
        let orch = server(Some(work_graph(dir).await), None)
            .await
            .with_settings(settings)
            .with_work_limits(limits)
            .with_notify(notify)
            .with_question_link(hylla_settings::shipped_question_link(
                hylla_config::DataFlavor::Stable,
            ))
            .with_apns(std::sync::Arc::new(sender));
        (orch, log)
    }

    /// A question reaches every phone registered in this serve's settings
    /// store: the store is handed to Apple push, which reads the phones'
    /// tokens from it. Observed on the wire at a stand-in for Apple's host.
    #[tokio::test]
    async fn an_asked_question_is_pushed_to_the_phones_in_the_serves_settings_store() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (orch, log) = phone_server(&dir).await;
        orch.run_card_create(CardCreateParams {
            card_id: Some("ship".into()),
            author: "orchestrator".into(),
            column: "backlog".into(),
            title: "ship".into(),
            body: "b".into(),
            refs: Vec::new(),
            work_refs: Vec::new(),
            parent_card_id: None,
            attachments: Vec::new(),
            to: Vec::new(),
            links: Vec::new(),
            ask: None,
        })
        .await
        .expect("card");

        let asked = orch
            .run_question_ask(QuestionAskParams {
                card_id: "ship".into(),
                author: "orchestrator".into(),
                title: "Ship it?".into(),
                body: "the private reasons".into(),
                refs: Vec::new(),
                work_refs: Vec::new(),
                attachments: Vec::new(),
                to: Vec::new(),
                links: Vec::new(),
            })
            .await
            .expect("ask");

        let pushed = asked.notify.expect("a question reports its push");
        assert_eq!(
            (pushed.status, pushed.error.as_deref()),
            (NotifyStatus::Sent, None)
        );
        let seen = log.lock().expect("log");
        assert_eq!(seen.len(), 1, "one push, to the one registered phone");
        assert_eq!(seen[0].path, format!("/3/device/{PHONE_TOKEN}"));
        let payload: serde_json::Value = serde_json::from_slice(&seen[0].body).expect("json");
        let link = url::Url::parse(payload["link"].as_str().expect("a tap link")).expect("url");
        assert_eq!(
            link.query_pairs()
                .find(|(k, _)| k == "id")
                .map(|(_, v)| v.into_owned()),
            Some(asked.node_id.clone()),
            "the tap opens the asked question"
        );
    }

    /// A push cannot render Markdown, so a question's link is said by its
    /// label, never its `./ref/` address. Apple push carries fixed words
    /// only; the line is what every sink that carries text is handed.
    #[tokio::test]
    async fn a_pushed_question_says_a_link_by_its_label() {
        let dir = tempfile::tempdir().expect("tempdir");
        let orch = board_server(&dir).await;
        orch.run_card_create(CardCreateParams {
            card_id: Some("ship".into()),
            author: "orchestrator".into(),
            column: "backlog".into(),
            title: "ship".into(),
            body: "b".into(),
            refs: Vec::new(),
            work_refs: Vec::new(),
            parent_card_id: None,
            attachments: Vec::new(),
            to: Vec::new(),
            links: Vec::new(),
            ask: None,
        })
        .await
        .expect("card");

        let asked = orch
            .run_question_ask(QuestionAskParams {
                card_id: "ship".into(),
                author: "orchestrator".into(),
                title: "Same rule as [the other card](./ref/c1)?".into(),
                body: "b".into(),
                refs: Vec::new(),
                work_refs: Vec::new(),
                attachments: Vec::new(),
                to: Vec::new(),
                links: vec![LinkWire {
                    key: "c1".into(),
                    target: LinkTargetWire::Card {
                        card_id: "ship".into(),
                    },
                }],
            })
            .await
            .expect("ask");

        let work = work_graph_reopen(&dir).await;
        let question = work
            .node(&super::super::search::parse_node_id(asked.node_id.clone()))
            .await
            .expect("the question");
        assert_eq!(
            BoardPush::question(&question).title,
            "Same rule as the other card?"
        );
    }

    fn named(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    /// Saves a living agent named `name` in `settings`, so its record holds
    /// the name.
    #[cfg(target_os = "macos")]
    async fn a_living_agent(settings: &hylla_settings::SettingsDb, name: &str) {
        // One type, short id and terminal per agent, so a test may hold several.
        let short = if name == "pinned" { "bbbbbb" } else { "aaaaaa" };
        living_agent_of_type(settings, name, short, &format!("reviewer-{short}")).await;
    }

    async fn living_agent_of_type(
        settings: &hylla_settings::SettingsDb,
        name: &str,
        short: &str,
        kind: &str,
    ) {
        let declared = hylla_settings::AgentTypeDeclaration {
            name: kind.to_owned(),
            constitutions: Vec::new(),
            lagom_limit: "builder".to_owned(),
            profile: String::new(),
            prompt_parts: Vec::new(),
            skills: Vec::new(),
            naming_rule: "{type}-{n}".to_owned(),
            start_folder_rule: "a fresh folder".to_owned(),
            working_folder_rule: "a lent checkout".to_owned(),
            when_cut_off: hylla_settings::WhenCutOff::Offer,
            fresh_or_kept: hylla_settings::AgentTypeFreshOrKept::FollowBoard,
            model: String::new(),
        };
        let kind = settings
            .agent_type_upsert(None, &declared.stated())
            .await
            .expect("a stored type");
        let agent = hylla_settings::NewAgentRecord {
            short_id: hylla_settings::ShortId::parse(short).expect("a short id"),
            name: name.to_owned(),
            type_id: kind.id,
            terminal: Some(format!("term-{short}")),
            start_folder: camino::Utf8PathBuf::from(format!("/agents/{short}")),
            hylla_made_start_folder: true,
            working_folder: None,
            started_at: time::OffsetDateTime::from_unix_timestamp(1_800_000_000).expect("a time"),
            host: None,
        };
        settings.agent_record_save(&agent).await.expect("saved");
        settings
            .agent_record_mark_living(&agent.short_id)
            .await
            .expect("living");
    }

    /// A card, a comment and a question to a name that ran and runs no more
    /// (a lock file there and free) are refused with `recipient-not-alive`,
    /// naming every such name at once, and nothing is written: a free lock
    /// file, one a claim left, and one a living agent's record holds alike. To
    /// a running session, the developer, and a name with no lock file (a
    /// pinned serve takes none) each is stored and delivered by name as
    /// before, and tells nothing. A record alone decides nothing either way:
    /// `pinned` has a living record and no lock file. The lock read answers
    /// only on macOS.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn names_held_a_write_to_a_name_not_running_is_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let sessions = tempfile::tempdir().expect("lock folder");
        for name in ["planner", "reviewer"] {
            std::fs::write(sessions.path().join(format!("{name}.lock")), b"").expect("a free lock");
        }
        let orch = board_server(&dir)
            .await
            .with_board_sessions_dir(sessions.path().to_owned());
        let settings = orch.settings_db().expect("settings");
        for name in ["planner", "tester", "builder-1", "reviewer", "pinned"] {
            settings
                .board_identity_bind(name, &format!("u-{name}"))
                .await
                .expect("bound");
        }
        a_living_agent(settings, "reviewer").await;
        a_living_agent(settings, "pinned").await;
        drop(hylla_settings::claim_board_name(sessions.path(), "tester").expect("tester ran"));
        let _running =
            hylla_settings::claim_board_name(sessions.path(), "builder-1").expect("held");
        let create = |key: &str, to: &[&str]| CardCreateParams {
            card_id: Some(key.into()),
            author: "orchestrator".into(),
            column: "backlog".into(),
            title: key.into(),
            body: "b".into(),
            to: named(to),
            ..CardCreateParams::default()
        };
        let err = orch
            .run_card_create(create(
                "gone",
                &[
                    "planner",
                    "tester",
                    "builder-1",
                    "pinned",
                    "reviewer",
                    "developer",
                ],
            ))
            .await
            .expect_err("three of them are not running");
        assert_eq!(err.code(), "recipient-not-alive", "{err}");
        assert!(
            err.to_string().contains("planner, tester, reviewer"),
            "every name not running is named at once: {err}"
        );
        assert!(
            orch.run_card_get(CardGetParams {
                card_id: "gone".into(),
                ..Default::default()
            })
            .await
            .is_err(),
            "nothing is written"
        );

        let sent = named(&["builder-1", "pinned", "developer"]);
        let card = orch
            .run_card_create(create("plan", &["builder-1", "pinned", "developer"]))
            .await
            .expect("card");
        let comment = |to: &[&str]| CardCommentParams {
            card_key: Some("plan".into()),
            author: Some("orchestrator".into()),
            body: "over to you".into(),
            to: named(to),
            ..CardCommentParams::default()
        };
        let said = orch
            .run_card_comment(comment(&["builder-1", "pinned", "developer"]))
            .await
            .expect("comment");
        let asked = orch
            .run_question_ask(QuestionAskParams {
                card_id: "plan".into(),
                author: "orchestrator".into(),
                title: "Which first?".into(),
                body: "a or b".into(),
                to: sent.clone(),
                ..QuestionAskParams::default()
            })
            .await
            .expect("ask");
        for out in [&card, &said, &asked] {
            assert!(
                serde_json::to_value(out)
                    .expect("json")
                    .get("not_held")
                    .is_none(),
                "{out:?}"
            );
        }
        let work = work_graph_reopen(&dir).await;
        for out in [&card, &said, &asked] {
            let item = work
                .node(&super::super::search::parse_node_id(out.node_id.clone()))
                .await
                .expect("stored");
            assert_eq!(item.to, sent, "stored by name as before: {out:?}");
        }
        let expected: BTreeSet<String> = [&card.node_id, &said.node_id, &asked.node_id]
            .into_iter()
            .cloned()
            .collect();
        for name in ["builder-1", "pinned"] {
            assert_eq!(channel_items(&dir, name).await, expected, "{name}");
        }

        let err = orch
            .run_card_comment(comment(&["builder-1", "reviewer"]))
            .await
            .expect_err("a living record with a free lock file is not running");
        assert_eq!(err.code(), "recipient-not-alive", "{err}");
        assert!(err.to_string().contains("reviewer"), "{err}");
    }

    /// With no lock folder who runs cannot be read: a send refuses nothing,
    /// is stored by name, and carries the core's text for that.
    #[tokio::test]
    async fn names_held_no_lock_folder_stores_and_says_it_could_not_check() {
        let dir = tempfile::tempdir().expect("tempdir");
        let orch = board_server(&dir).await;
        let settings = orch.settings_db().expect("settings");
        settings
            .board_identity_bind("planner", "u-planner")
            .await
            .expect("bound");
        let card = orch
            .run_card_create(CardCreateParams {
                card_id: Some("plan".into()),
                author: "orchestrator".into(),
                column: "backlog".into(),
                title: "plan".into(),
                body: "b".into(),
                to: named(&["planner"]),
                ..CardCreateParams::default()
            })
            .await
            .expect("stored");
        assert_eq!(
            serde_json::to_value(&card).expect("json")["not_held"],
            serde_json::json!({"names": [], "note": hylla_work::NOT_READ_NOTE}),
            "{card:?}"
        );
    }

    /// When who holds the names could not be read, the answer names nobody
    /// and carries the core's text for that; a read that names nobody adds
    /// nothing to the answer.
    #[test]
    fn names_held_a_failed_read_is_told_and_names_nobody() {
        let failed = hylla_work::Addressed {
            to: named(&["planner"]),
            unread: Some(hylla_work::queue_holder::HolderUnknown::UnsupportedPlatform),
            ..hylla_work::Addressed::default()
        };
        assert_eq!(
            NotHeldOutput::told(&failed),
            Some(NotHeldOutput {
                names: Vec::new(),
                note: hylla_work::NOT_READ_NOTE.to_owned(),
            })
        );
        assert_eq!(NotHeldOutput::told(&hylla_work::Addressed::default()), None);
    }

    /// An answer and a follow-up go to whoever asked: a reply is never refused
    /// because its asker is not running now. It is stored by name and the
    /// sender is told. An asker a running serve holds, and the developer, are
    /// never named. The lock read answers only on macOS.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn names_held_an_answer_names_an_asker_nobody_holds() {
        let dir = tempfile::tempdir().expect("tempdir");
        let sessions = tempfile::tempdir().expect("lock folder");
        for name in ["planner", "reviewer", "developer"] {
            std::fs::write(sessions.path().join(format!("{name}.lock")), b"").expect("a free lock");
        }
        let orch = board_server(&dir)
            .await
            .with_board_sessions_dir(sessions.path().to_owned());
        let settings = orch.settings_db().expect("settings");
        for name in ["planner", "reviewer"] {
            settings
                .board_identity_bind(name, &format!("u-{name}"))
                .await
                .expect("bound");
        }
        let _reviewer =
            hylla_settings::claim_board_name(sessions.path(), "reviewer").expect("held");
        orch.run_card_create(CardCreateParams {
            card_id: Some("plan".into()),
            author: "orchestrator".into(),
            column: "backlog".into(),
            title: "plan".into(),
            body: "b".into(),
            ..CardCreateParams::default()
        })
        .await
        .expect("card");
        let ask = |by: &str, title: &str| QuestionAskParams {
            card_id: "plan".into(),
            author: by.into(),
            title: title.into(),
            body: "a or b".into(),
            to: named(&["developer"]),
            ..QuestionAskParams::default()
        };
        let reply = |question: &str, follow_up: Option<FollowUpParams>| QuestionAnswerParams {
            question_id: question.to_owned(),
            author: "orchestrator".into(),
            body: "a".into(),
            follow_up,
            links: Vec::new(),
        };
        let by_planner = orch
            .run_question_ask(ask("planner", "Which first?"))
            .await
            .expect("ask");
        let followed = orch
            .run_question_answer(reply(
                &by_planner.node_id,
                Some(FollowUpParams {
                    title: "Why a?".into(),
                    refs: Vec::new(),
                    work_refs: Vec::new(),
                }),
            ))
            .await
            .expect("follow-up");
        let answered = orch
            .run_question_answer(reply(&by_planner.node_id, None))
            .await
            .expect("answer");
        for out in [&followed, &answered] {
            assert_eq!(
                serde_json::to_value(out).expect("json")["not_held"],
                serde_json::json!({"names": ["planner"], "note": hylla_work::NOT_HELD_NOTE}),
                "{out:?}"
            );
        }
        let work = work_graph_reopen(&dir).await;
        let stored = work
            .node(&super::super::search::parse_node_id(
                answered.node_id.clone(),
            ))
            .await
            .expect("stored");
        assert_eq!(stored.to, named(&["planner"]), "stored by name as before");

        let by_reviewer = orch
            .run_question_ask(ask("reviewer", "Which second?"))
            .await
            .expect("ask");
        let held = orch
            .run_question_answer(reply(&by_reviewer.node_id, None))
            .await
            .expect("answer");
        let limits = *orch.limits_for("test").expect("limits");
        let served = orch.work_graph().expect("work graph");
        let card = served.id_for(WorkNodeKind::Card, "plan").expect("card id");
        let by_developer = served
            .ask(
                &card,
                NewQuestion {
                    key: "by-developer".into(),
                    author: Author::new(hylla_work::DEVELOPER).expect("author"),
                    title: "Which third?".into(),
                    body: "a or b".into(),
                    refs: Vec::new(),
                    to: named(&["orchestrator"]),
                    terminal: None,
                },
                &limits,
                &[],
            )
            .await
            .expect("the developer asks");
        let to_developer = orch
            .run_question_answer(reply(&by_developer.id.to_string(), None))
            .await
            .expect("answer");
        for out in [&held, &to_developer] {
            assert!(
                serde_json::to_value(out)
                    .expect("json")
                    .get("not_held")
                    .is_none(),
                "{out:?}"
            );
        }
    }

    /// An edit of who a card goes to checks only the names it adds: an added
    /// name proven not running (a free lock file) refuses the edit, one a
    /// living agent's record holds included; a name already on the card is
    /// not checked again, so an edit that only takes names off is never
    /// refused for a name that stays;
    /// an added running name is stored and tells nothing. A move and a pin of
    /// the same card carry no such field. The lock read answers only on macOS.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn names_held_a_recipients_change_names_only_added_names() {
        let dir = tempfile::tempdir().expect("tempdir");
        let sessions = tempfile::tempdir().expect("lock folder");
        for name in ["planner", "builder-1", "reviewer"] {
            std::fs::write(sessions.path().join(format!("{name}.lock")), b"").expect("a free lock");
        }
        let orch = board_server(&dir)
            .await
            .with_board_sessions_dir(sessions.path().to_owned());
        let settings = orch.settings_db().expect("settings");
        for name in ["planner", "builder-1", "reviewer"] {
            settings
                .board_identity_bind(name, &format!("u-{name}"))
                .await
                .expect("bound");
        }
        a_living_agent(settings, "reviewer").await;
        let planner = hylla_settings::claim_board_name(sessions.path(), "planner").expect("held");
        let made = orch
            .run_card_create(CardCreateParams {
                card_id: Some("plan".into()),
                author: "orchestrator".into(),
                column: "backlog".into(),
                title: "plan".into(),
                body: "b".into(),
                to: named(&["planner"]),
                ..CardCreateParams::default()
            })
            .await
            .expect("card");
        assert!(made.not_held.is_none(), "control: planner runs: {made:?}");
        drop(planner);
        let edit = |to: &[&str]| CardEditParams {
            card_key: "plan".into(),
            author: "orchestrator".into(),
            version: None,
            title: None,
            body: None,
            links: None,
            to: Some(named(to)),
            editors: None,
            make_project_owned: false,
        };
        for (to, gone) in [
            (&["planner", "builder-1"][..], "builder-1"),
            (&["planner", "reviewer"][..], "reviewer"),
        ] {
            let err = orch
                .run_card_edit(edit(to))
                .await
                .expect_err("an added name not running");
            assert_eq!(err.code(), "recipient-not-alive", "{err}");
            assert!(err.to_string().contains(gone), "{err}");
            assert!(!err.to_string().contains("planner"), "planner stays: {err}");
        }
        let _builder =
            hylla_settings::claim_board_name(sessions.path(), "builder-1").expect("held");
        let added = orch
            .run_card_edit(edit(&["planner", "builder-1"]))
            .await
            .expect("planner stays, builder-1 runs");
        let held = orch
            .run_card_edit(edit(&["builder-1"]))
            .await
            .expect("an edit that only takes names off");
        let moved = orch
            .run_card_move(CardMoveParams {
                card_key: "plan".into(),
                author: "orchestrator".into(),
                column: "backlog".into(),
                position: Some(0),
                ask: None,
            })
            .await
            .expect("move");
        let pinned = orch
            .run_card_pin(CardPinParams {
                card_key: "plan".into(),
                author: "orchestrator".into(),
                pinned: true,
            })
            .await
            .expect("pin");
        for json in [
            serde_json::to_value(&added).expect("json"),
            serde_json::to_value(&held).expect("json"),
            serde_json::to_value(&moved).expect("json"),
            serde_json::to_value(&pinned).expect("json"),
        ] {
            assert!(json.get("not_held").is_none(), "{json}");
        }
        let work = work_graph_reopen(&dir).await;
        let card = work
            .node(&super::super::search::parse_node_id(held.node_id.clone()))
            .await
            .expect("stored");
        assert_eq!(card.to, named(&["builder-1"]));
    }

    /// Takes `name` off the board through the core's removal in `sessions`, and checks it is
    /// bound no more and its lock file is left there, free.
    #[cfg(target_os = "macos")]
    async fn taken_off(
        settings: &hylla_settings::SettingsDb,
        sessions: &std::path::Path,
        name: &str,
    ) {
        let removed = hylla_settings::remove_board_name(settings, sessions, name)
            .await
            .expect("taken off");
        assert_eq!(removed.name, name);
        let names = settings.board_names().await.expect("names");
        assert!(names.identity(name).is_none(), "{name} is bound no more");
        assert!(
            sessions.join(format!("{name}.lock")).exists(),
            "the removal leaves its lock file, so the lock reads free"
        );
    }

    /// An orchestrator serve reading board-name locks in `sessions`, with `orchestrator`,
    /// `test1` and `reviewer` bound, a living agent holding `reviewer`, and cards `a` and
    /// `b` made by `orchestrator`; and the lock on `reviewer` a running serve holds, held
    /// while it is kept.
    #[cfg(target_os = "macos")]
    async fn taken_off_server(
        dir: &tempfile::TempDir,
        sessions: &tempfile::TempDir,
    ) -> (HyllaServer, hylla_settings::BoardNameClaim) {
        let orch = board_server(dir)
            .await
            .with_board_sessions_dir(sessions.path().to_owned());
        let settings = orch.settings_db().expect("settings");
        for name in ["orchestrator", "test1", "reviewer"] {
            settings
                .board_identity_bind(name, &format!("u-{name}"))
                .await
                .expect("bound");
        }
        a_living_agent(settings, "reviewer").await;
        for key in ["a", "b"] {
            orch.run_card_create(CardCreateParams {
                card_id: Some(key.into()),
                author: "orchestrator".into(),
                column: "backlog".into(),
                title: key.into(),
                body: "b".into(),
                ..CardCreateParams::default()
            })
            .await
            .expect("card");
        }
        let reviewer = hylla_settings::claim_board_name(sessions.path(), "reviewer").expect("held");
        (orch, reviewer)
    }

    /// A comment by `orchestrator` on `card` addressed to `to`.
    #[cfg(target_os = "macos")]
    fn sent_on(card: &str, to: &[&str]) -> CardCommentParams {
        CardCommentParams {
            card_key: Some(card.into()),
            author: Some("orchestrator".into()),
            body: "over to you".into(),
            to: named(to),
            ..CardCommentParams::default()
        }
    }

    /// It fails when a send to a name taken off the board is not refused: on a card it wrote
    /// on it is known and refused as not running, and on a card it never wrote on it is refused
    /// as unknown. The control is a bound name a running serve holds: it is taken on both
    /// cards with no note. The lock read answers only on macOS.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn names_held_a_name_taken_off_is_known_only_on_a_card_it_wrote_on() {
        let dir = tempfile::tempdir().expect("tempdir");
        let sessions = tempfile::tempdir().expect("board sessions folder");
        let (orch, _reviewer) = taken_off_server(&dir, &sessions).await;
        orch.run_card_comment(CardCommentParams {
            card_key: Some("a".into()),
            author: Some("test1".into()),
            body: "mine".into(),
            ..CardCommentParams::default()
        })
        .await
        .expect("test1 writes on a");
        let settings = orch.settings_db().expect("settings");
        taken_off(settings, sessions.path(), "test1").await;

        let err = orch
            .run_card_comment(sent_on("a", &["test1"]))
            .await
            .expect_err("a writer on the card is known, and not running");
        assert_eq!(err.code(), "recipient-not-alive", "{err}");
        assert!(err.to_string().contains("test1"), "{err}");
        let err = orch
            .run_card_comment(sent_on("b", &["test1"]))
            .await
            .expect_err("unknown on a card it never wrote on");
        assert_eq!(err.code(), "recipient-invalid", "{err}");
        assert!(err.to_string().contains("test1"), "{err}");
        for card in ["a", "b"] {
            let held = orch
                .run_card_comment(sent_on(card, &["reviewer"]))
                .await
                .expect("control: a bound name is known");
            assert!(
                serde_json::to_value(&held)
                    .expect("json")
                    .get("not_held")
                    .is_none(),
                "{card}: {held:?}"
            );
        }
    }

    /// It fails when a send to a name taken off the board but still declared a default
    /// recipient is not refused as not running (it is known, so not as unknown), or when the
    /// stored defaults change. The control is a bound name a running serve holds: it is taken
    /// with no note. The lock read answers only on macOS.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn names_held_a_name_taken_off_stays_known_while_it_is_a_default() {
        let dir = tempfile::tempdir().expect("tempdir");
        let sessions = tempfile::tempdir().expect("board sessions folder");
        let (orch, _reviewer) = taken_off_server(&dir, &sessions).await;
        let settings = orch.settings_db().expect("settings");
        settings
            .board_recipients_set(&hylla_settings::BoardRecipients {
                default: named(&["test1"]),
            })
            .await
            .expect("recipients");
        taken_off(settings, sessions.path(), "test1").await;

        let err = orch
            .run_card_comment(sent_on("b", &["test1"]))
            .await
            .expect_err("a declared default is known, and not running");
        assert_eq!(err.code(), "recipient-not-alive", "{err}");
        assert!(err.to_string().contains("test1"), "{err}");
        assert_eq!(
            settings
                .board_recipients()
                .await
                .expect("read")
                .map(|r| r.default),
            Some(named(&["test1"])),
            "the declared defaults stay as he set them"
        );
        let held = orch
            .run_card_comment(sent_on("b", &["reviewer"]))
            .await
            .expect("control: a bound name is known");
        assert!(
            serde_json::to_value(&held)
                .expect("json")
                .get("not_held")
                .is_none(),
            "{held:?}"
        );
    }

    /// It fails when a name taken off the board, that wrote nothing on the card and is no
    /// default, is not refused as unknown, or when the refused send writes anything. The
    /// control is a bound name a running serve holds: it is taken with no note. The lock read
    /// answers only on macOS.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn names_held_a_name_taken_off_and_named_nowhere_else_is_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let sessions = tempfile::tempdir().expect("board sessions folder");
        let (orch, _reviewer) = taken_off_server(&dir, &sessions).await;
        let settings = orch.settings_db().expect("settings");
        taken_off(settings, sessions.path(), "test1").await;

        let err = orch
            .run_card_comment(sent_on("b", &["test1"]))
            .await
            .expect_err("unknown");
        assert_eq!(err.code(), "recipient-invalid", "{err}");
        assert!(err.to_string().contains("test1"), "{err}");
        let err = orch
            .run_card_create(CardCreateParams {
                card_id: Some("c".into()),
                author: "orchestrator".into(),
                column: "backlog".into(),
                title: "c".into(),
                body: "b".into(),
                to: named(&["test1"]),
                ..CardCreateParams::default()
            })
            .await
            .expect_err("unknown");
        assert_eq!(err.code(), "recipient-invalid", "{err}");
        let held = orch
            .run_card_comment(sent_on("b", &["reviewer"]))
            .await
            .expect("control: a bound name is known");
        assert!(
            serde_json::to_value(&held)
                .expect("json")
                .get("not_held")
                .is_none(),
            "{held:?}"
        );
        let thread = orch
            .run_card_get(CardGetParams {
                card_id: "b".into(),
                include_threads: Some(true),
                ..Default::default()
            })
            .await
            .expect("read");
        assert_eq!(thread.comments.len(), 1, "only the control was written");
    }

    /// What a serve bound to `session` would hand its session now, as item ids.
    pub(super) async fn channel_items(dir: &tempfile::TempDir, session: &str) -> BTreeSet<String> {
        let channel = crate::board_channel::BoardChannel::new(
            std::time::Duration::from_millis(1),
            Author::new(session).expect("session"),
            None,
        );
        let work = std::sync::Arc::new(work_graph_reopen(dir).await);
        let mut watcher = crate::board_channel::Watcher::start(channel, work, None);
        watcher
            .poll()
            .await
            .expect("poll")
            .into_iter()
            .map(|e| e.item.to_string())
            .collect()
    }

    /// An orchestrator's card, comment and question addressed to `planner`
    /// reach a channel bound to `planner`, not one bound to `orchestrator`,
    /// and never the developer's phone. A comment naming the developer too,
    /// or naming no one, pushes to his phone as before.
    #[tokio::test]
    async fn an_item_addressed_to_another_session_reaches_it_and_not_the_phone() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (orch, log) = phone_server(&dir).await;
        orch.settings_db()
            .expect("settings")
            .board_identity_bind("planner", "u-planner")
            .await
            .expect("planner's serve bound its name");
        let card = orch
            .run_card_create(CardCreateParams {
                card_id: Some("plan".into()),
                author: "orchestrator".into(),
                column: "backlog".into(),
                title: "plan".into(),
                body: "b".into(),
                to: named(&["planner"]),
                ..CardCreateParams::default()
            })
            .await
            .expect("card");
        let comment = |to: &[&str]| CardCommentParams {
            card_key: Some("plan".into()),
            author: Some("orchestrator".into()),
            body: "over to you".into(),
            to: named(to),
            ..CardCommentParams::default()
        };
        let said = orch
            .run_card_comment(comment(&["planner"]))
            .await
            .expect("comment");
        let asked = orch
            .run_question_ask(QuestionAskParams {
                card_id: "plan".into(),
                author: "orchestrator".into(),
                title: "Which first?".into(),
                body: "a or b".into(),
                to: named(&["planner"]),
                ..QuestionAskParams::default()
            })
            .await
            .expect("ask");
        for (what, out) in [("comment", &said), ("question", &asked)] {
            let status = out.notify.as_ref().map(|n| n.status);
            assert_eq!(status, Some(NotifyStatus::Elsewhere), "{what}: {out:?}");
        }
        assert!(
            log.lock().expect("log").is_empty(),
            "nothing addressed to another session reaches the phone"
        );

        let planner = channel_items(&dir, "planner").await;
        let expected: BTreeSet<String> = [&card.node_id, &said.node_id, &asked.node_id]
            .into_iter()
            .cloned()
            .collect();
        assert_eq!(planner, expected, "the planner's channel gets all three");
        assert!(
            channel_items(&dir, "orchestrator").await.is_empty(),
            "the writer's own channel gets none of it"
        );

        let both = orch
            .run_card_comment(comment(&["planner", "developer"]))
            .await
            .expect("comment to both");
        let nobody_named = orch
            .run_card_comment(comment(&[]))
            .await
            .expect("comment as before");
        for out in [&both, &nobody_named] {
            let status = out.notify.as_ref().map(|n| n.status);
            assert_eq!(status, Some(NotifyStatus::Sent), "{out:?}");
        }
        assert_eq!(log.lock().expect("log").len(), 2, "one push for each");
        assert!(channel_items(&dir, "planner").await.contains(&both.node_id));

        let batch = orch
            .run_board_batch(BoardBatchParams {
                author: "orchestrator".into(),
                items: vec![BoardBatchItem::Comment {
                    card_key: "plan".into(),
                    body: "batched".into(),
                    escalate: false,
                    label: None,
                    notify: None,
                    to: named(&["planner"]),
                    links: Vec::new(),
                }],
            })
            .await
            .expect("batch");
        let Some(BatchItemResult::Written(batched)) = &batch.items[0].result else {
            panic!("a written comment: {batch:?}");
        };
        let status = batched.notify.as_ref().map(|n| n.status);
        assert_eq!(status, Some(NotifyStatus::Elsewhere), "{batched:?}");
        assert_eq!(
            log.lock().expect("log").len(),
            2,
            "a batch pushes nothing either"
        );
        assert!(
            channel_items(&dir, "planner")
                .await
                .contains(&batched.node_id)
        );
    }

    /// A recipient list a channel could not tell apart, or one naming the
    /// writer, refuses the write with nothing written; a card-pinned agent
    /// names no recipients.
    #[tokio::test]
    async fn bad_recipients_are_refused_before_anything_is_written() {
        let dir = tempfile::tempdir().expect("tempdir");
        let orch = board_server(&dir).await;
        orch.run_card_create(CardCreateParams {
            card_id: Some("plan".into()),
            author: "orchestrator".into(),
            column: "backlog".into(),
            title: "plan".into(),
            body: "b".into(),
            ..CardCreateParams::default()
        })
        .await
        .expect("card");
        orch.settings_db()
            .expect("settings")
            .board_identity_bind("planner", "u-planner")
            .await
            .expect("planner's serve bound its name");
        let before = channel_items(&dir, "planner").await;
        for to in [
            named(&["planner", "planner"]),
            named(&[" planner"]),
            named(&[""]),
            named(&["Planner"]),
            named(&["orchestrator"]),
            named(&["ghost"]),
        ] {
            let err = orch
                .run_card_comment(CardCommentParams {
                    card_key: Some("plan".into()),
                    author: Some("orchestrator".into()),
                    body: "x".into(),
                    to: to.clone(),
                    ..CardCommentParams::default()
                })
                .await
                .expect_err("refused");
            assert_eq!(err.code(), "recipient-invalid", "{to:?}: {err}");
            let err = orch
                .run_card_create(CardCreateParams {
                    card_id: Some("other".into()),
                    author: "orchestrator".into(),
                    column: "backlog".into(),
                    title: "other".into(),
                    body: "b".into(),
                    to: to.clone(),
                    ..CardCreateParams::default()
                })
                .await
                .expect_err("refused");
            assert_eq!(err.code(), "recipient-invalid", "{to:?}: {err}");
            let err = orch
                .run_question_ask(QuestionAskParams {
                    card_id: "plan".into(),
                    author: "orchestrator".into(),
                    title: "t".into(),
                    body: "b".into(),
                    to: to.clone(),
                    ..QuestionAskParams::default()
                })
                .await
                .expect_err("refused");
            assert_eq!(err.code(), "recipient-invalid", "{to:?}: {err}");
        }
        let thread = orch
            .run_card_get(CardGetParams {
                card_id: "plan".into(),
                include_threads: Some(true),
                ..Default::default()
            })
            .await
            .expect("read");
        assert!(thread.comments.is_empty() && thread.questions.is_empty());
        assert_eq!(before, channel_items(&dir, "planner").await);

        let agent = server(Some(work_graph_reopen(&dir).await), Some(pin())).await;
        let err = agent
            .run_card_comment(CardCommentParams {
                body: "x".into(),
                to: named(&["planner"]),
                ..CardCommentParams::default()
            })
            .await
            .expect_err("an agent names no one");
        assert_eq!(err.code(), "recipients-forbidden", "{err}");
    }

    /// An agent addresses a session only by setting `to`, and an older name
    /// reaches its session under its current name. Nothing is read out of
    /// the text: a typed `@name`, known or not, and an email
    /// address add no one and refuse nothing, and the text saves as typed.
    #[tokio::test]
    async fn an_agent_addresses_by_to_or_alias_never_by_typed_name() {
        let dir = tempfile::tempdir().expect("tempdir");
        let orch = board_server(&dir).await;
        let settings = orch.settings_db().expect("settings").clone();
        settings
            .seed_default_board_aliases()
            .await
            .expect("aliases");
        settings
            .board_identity_bind("planner", "u-planner")
            .await
            .expect("bind");
        settings
            .board_identity_bind("orch", "u-orch")
            .await
            .expect("bind");
        orch.run_card_create(CardCreateParams {
            card_id: Some("plan".into()),
            author: "planner".into(),
            column: "backlog".into(),
            title: "plan".into(),
            body: "b".into(),
            ..CardCreateParams::default()
        })
        .await
        .expect("card");
        let say = |body: &str, to: &[&str]| CardCommentParams {
            card_key: Some("plan".into()),
            author: Some("planner".into()),
            body: body.into(),
            to: named(to),
            ..CardCommentParams::default()
        };
        let typed = orch
            .run_card_comment(say("@orch can you take this? mail evan@example.com", &[]))
            .await
            .expect("a typed name is plain text");
        let aliased = orch
            .run_card_comment(say("over to you", &["orchestrator"]))
            .await
            .expect("an older name");
        let ghost = orch
            .run_card_comment(say("@ghost are you there?", &["orch"]))
            .await
            .expect("a typed unknown name refuses nothing");

        let thread = orch
            .run_card_get(CardGetParams {
                card_id: "plan".into(),
                include_threads: Some(true),
                ..Default::default()
            })
            .await
            .expect("read");
        let said = |id: &str| {
            thread
                .comments
                .iter()
                .find(|c| c.node_id == id)
                .map(|c| (c.to.clone(), c.body.clone()))
        };
        assert_eq!(
            said(&typed.node_id),
            Some((
                named(&[]),
                "@orch can you take this? mail evan@example.com".to_owned()
            )),
            "no one named in `to` is no one added, and the text as typed"
        );
        assert_eq!(said(&aliased.node_id).map(|s| s.0), Some(named(&["orch"])));
        assert_eq!(
            said(&ghost.node_id),
            Some((named(&["orch"]), "@ghost are you there?".to_owned()))
        );
    }

    /// Every addressed write checks its recipients against its own card's
    /// writers, so a send reads the same rows beside any number of other
    /// cards. Each size sends on a fresh card, so the sent card's own thread
    /// is the same at every size.
    #[tokio::test]
    async fn an_addressed_comment_reads_no_row_of_another_card() {
        let dir = tempfile::tempdir().expect("tempdir");
        let orch = board_server(&dir).await;
        let work = orch.work_for("test").expect("work");
        // (other cards, rows the send read)
        let mut measured: Vec<(usize, u64)> = Vec::new();
        let mut created = 0;
        for unrelated in [0, 16, 64] {
            for index in created..unrelated {
                orch.run_card_create(CardCreateParams {
                    card_id: Some(format!("other-{index}")),
                    author: "planner".into(),
                    column: "backlog".into(),
                    title: "other".into(),
                    body: "b".into(),
                    ..CardCreateParams::default()
                })
                .await
                .expect("other card");
                let other = work
                    .id_for(WorkNodeKind::Card, &format!("other-{index}"))
                    .expect("other id");
                for entry in 0..2 {
                    work.create(
                        NewWorkNode {
                            kind: WorkNodeKind::Comment,
                            key: format!("other-thread-{index}-{entry}"),
                            author: Author::new(format!("writer-{index}")).expect("writer"),
                            body: "Another card's thread. ".repeat(32),
                            to: Vec::new(),
                        },
                        &[(WorkEdgeKind::On, other.clone())],
                    )
                    .await
                    .expect("other thread entry");
                }
            }
            created = unrelated;
            let key = format!("sent-on-{unrelated}");
            orch.run_card_create(CardCreateParams {
                card_id: Some(key.clone()),
                author: "planner".into(),
                column: "backlog".into(),
                title: "sent on".into(),
                body: "b".into(),
                ..CardCreateParams::default()
            })
            .await
            .expect("card sent on");
            let before = work
                .reader_payload_row_count()
                .expect("real adapter observer");
            let sent = orch
                .run_card_comment(CardCommentParams {
                    card_key: Some(key),
                    author: Some("orchestrator".into()),
                    body: "over to you".into(),
                    notify: Some(false),
                    to: named(&["planner"]),
                    ..CardCommentParams::default()
                })
                .await
                .expect("the card's maker is a writer on it");
            measured.push((
                unrelated,
                work.reader_payload_row_count().expect("observer") - before,
            ));
            let persisted = work
                .node(&super::super::search::parse_node_id(sent.node_id))
                .await
                .expect("independent persisted read");
            assert_eq!(persisted.to, named(&["planner"]));
        }
        println!("ADDRESSED_SEND_ROWS {measured:?}");
        let (_, alone) = measured[0];
        for &(unrelated, rows) in &measured {
            assert_eq!(
                rows, alone,
                "beside {unrelated} other cards a send read {rows} rows; beside none it read \
                 {alone}: {measured:?}"
            );
        }
    }

    /// A card's maker is whoever wrote its first version, as the board read
    /// names it: a pin by someone else writes HEAD under their name, and the
    /// maker stays a writer on the card.
    #[tokio::test]
    async fn a_card_pinned_by_another_writer_keeps_its_maker_addressable() {
        let dir = tempfile::tempdir().expect("tempdir");
        let orch = board_server(&dir).await;
        orch.run_card_create(CardCreateParams {
            card_id: Some("plan".into()),
            author: "planner".into(),
            column: "backlog".into(),
            title: "plan".into(),
            body: "b".into(),
            ..CardCreateParams::default()
        })
        .await
        .expect("card");
        orch.run_card_pin(CardPinParams {
            card_key: "plan".into(),
            author: "reviewer".into(),
            pinned: true,
        })
        .await
        .expect("pin");
        let work = orch.work_for("test").expect("work");
        let card = work.id_for(WorkNodeKind::Card, "plan").expect("card id");
        assert_eq!(
            work.node(&card).await.expect("card").author.as_str(),
            "reviewer",
            "control: HEAD is the pinner's, so a maker taken from HEAD would be wrong"
        );
        assert_eq!(
            orch.run_card_get(CardGetParams {
                card_id: "plan".into(),
                ..Default::default()
            })
            .await
            .unwrap()
            .author,
            "planner"
        );
        for params in [
            BoardGetParams::default(),
            BoardGetParams {
                limit: Some(10),
                ..Default::default()
            },
            BoardGetParams {
                card_ids: Some(vec!["plan".into()]),
                ..Default::default()
            },
        ] {
            let board = orch.run_board_get(params).await.unwrap();
            assert_eq!(
                board
                    .cards
                    .iter()
                    .find(|c| c.card_id == "plan")
                    .unwrap()
                    .author,
                "planner"
            );
        }
        let say = |to: &[&str]| CardCommentParams {
            card_key: Some("plan".into()),
            author: Some("orchestrator".into()),
            body: "over to you".into(),
            notify: Some(false),
            to: named(to),
            ..CardCommentParams::default()
        };
        orch.run_card_comment(say(&["planner"]))
            .await
            .expect("the maker is a writer on the card it made");
    }

    /// An agent changes who a card goes to with `hylla_card_edit`'s `to`:
    /// each name checked as a pick is, a history line naming who changed
    /// what, and `to` on its own, never beside a
    /// title, text or links. A card never goes to its maker.
    #[tokio::test]
    async fn an_agent_changes_who_a_card_goes_to_with_a_line_naming_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let orch = board_server(&dir).await;
        let settings = orch.settings_db().expect("settings").clone();
        for name in ["planner", "builder"] {
            settings
                .board_identity_bind(name, &format!("u-{name}"))
                .await
                .expect("bind");
        }
        orch.run_card_create(CardCreateParams {
            card_id: Some("plan".into()),
            author: "planner".into(),
            column: "backlog".into(),
            title: "plan".into(),
            body: "b".into(),
            to: named(&["developer"]),
            ..CardCreateParams::default()
        })
        .await
        .expect("card");
        let edit = |to: Option<Vec<String>>, title: Option<String>| CardEditParams {
            card_key: "plan".into(),
            author: "orchestrator".into(),
            version: None,
            title,
            body: None,
            links: None,
            to,
            editors: None,
            make_project_owned: false,
        };
        let changed = orch
            .run_card_edit(edit(Some(named(&["developer", "builder"])), None))
            .await
            .expect("builder added");
        assert_eq!(changed.author, "orchestrator");
        let read = || async {
            orch.run_card_get(CardGetParams {
                card_id: "plan".into(),
                include_threads: Some(true),
                ..Default::default()
            })
            .await
            .expect("read")
        };
        let card = read().await;
        assert_eq!(card.to, named(&["developer", "builder"]));
        assert!(
            card.comments.iter().all(|c| c.kind != "board_change"),
            "the line is history, not thread: {:?}",
            card.comments
        );
        let history = orch
            .run_card_history(CardHistoryParams {
                card_key: "plan".into(),
            })
            .await
            .expect("history");
        let line = history.board_changes.last().expect("a line");
        assert_eq!(
            (line.kind.as_str(), line.author.as_str(), line.body.as_str()),
            ("board_change", "orchestrator", "Added builder.")
        );
        assert_eq!(
            line.change.as_ref().map(|c| c["action"].clone()),
            Some(serde_json::json!("recipients"))
        );

        for (to, title, code) in [
            (named(&["ghost"]), None, "recipient-invalid"),
            (named(&["planner"]), None, "recipient-invalid"),
            (
                named(&["builder"]),
                Some("New".to_owned()),
                "recipient-invalid",
            ),
        ] {
            let err = orch
                .run_card_edit(edit(Some(to.clone()), title))
                .await
                .expect_err("refused");
            assert_eq!(err.code(), code, "{to:?}: {err}");
        }
        assert_eq!(
            read().await.to,
            named(&["developer", "builder"]),
            "nothing changed"
        );
    }

    /// Files named on create and on ask are probed before anything is written
    /// and attached once the card or question lands; a missing file refuses
    /// the call with nothing written.
    #[tokio::test]
    async fn create_and_ask_attach_their_files_and_a_bad_path_writes_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        // The project the server works in: its files are linked where they lie.
        let files = tempfile::tempdir().expect("files");
        std::fs::create_dir_all(files.path().join(".git")).expect("a repository");
        let orch = board_server(&dir).await.with_working_dir(files.path());
        orch.settings_db()
            .expect("settings")
            .seed_default_attachment_limits()
            .await
            .expect("limits");
        orch.settings_db()
            .expect("settings")
            .seed_default_attachment_folder()
            .await
            .expect("folder");
        let png = files.path().join("shot.png");
        std::fs::write(&png, b"\x89PNG\r\n\x1a\nbody").expect("png");
        let png = png.to_str().expect("utf8").to_owned();
        let gone = files.path().join("gone.png");
        let gone = gone.to_str().expect("utf8").to_owned();
        let create = |key: &str, attachments: Vec<String>| CardCreateParams {
            card_id: Some(key.into()),
            author: "orchestrator".into(),
            column: "backlog".into(),
            title: key.into(),
            body: "b".into(),
            refs: Vec::new(),
            work_refs: Vec::new(),
            parent_card_id: None,
            attachments,
            to: Vec::new(),
            links: Vec::new(),
            ask: None,
        };
        let ask = |attachments: Vec<String>| QuestionAskParams {
            card_id: "shots".into(),
            author: "orchestrator".into(),
            title: "Which shot?".into(),
            body: "which?".into(),
            refs: Vec::new(),
            work_refs: Vec::new(),
            attachments,
            to: Vec::new(),
            links: Vec::new(),
        };

        let refused = orch
            .run_card_create(create("bad", vec![png.clone(), gone.clone()]))
            .await
            .unwrap_err();
        assert_eq!(refused.code(), "attachment-invalid", "{refused:?}");
        let work = orch.work_for("hylla_card_create").expect("work");
        let bad = work.id_for(WorkNodeKind::Card, "bad").expect("id");
        assert!(
            work.node(&bad).await.is_err(),
            "a refused create writes no card"
        );

        orch.run_card_create(create("shots", vec![png.clone()]))
            .await
            .expect("create");
        let asked = orch.run_question_ask(ask(vec![png])).await.expect("ask");
        let refused = orch.run_question_ask(ask(vec![gone])).await.unwrap_err();
        assert_eq!(refused.code(), "attachment-invalid", "{refused:?}");

        let board = orch
            .run_board_get(BoardGetParams {
                limit: None,
                include_archived: false,
                include_threads: Some(true),
                ..BoardGetParams::default()
            })
            .await
            .expect("board");
        let shots = board
            .cards
            .iter()
            .find(|c| c.card_id == "shots")
            .expect("card");
        let names = |a: &[AttachmentDto]| -> Vec<String> {
            a.iter().map(|a| a.file_name.clone()).collect()
        };
        assert_eq!(names(&shots.attachments), ["shot.png"]);
        let [question] = shots.questions.as_slice() else {
            panic!("the refused ask wrote no question: {:?}", shots.questions);
        };
        assert_eq!(question.node_id, asked.node_id);
        assert_eq!(names(&question.attachments), ["shot.png"]);
    }

    /// A file from outside the project is copied in before the card or the
    /// question is written: a copy that fails refuses the call with no card,
    /// no question and no copy left behind.
    #[tokio::test]
    async fn a_copy_that_fails_writes_no_card_and_no_question() {
        let dir = tempfile::tempdir().expect("tempdir");
        let project = tempfile::tempdir().expect("project");
        std::fs::create_dir_all(project.path().join(".git")).expect("a repository");
        // `.hylla` as a file: the attachments folder below it cannot be made,
        // so the copy fails after every check before it passed.
        std::fs::write(project.path().join(".hylla"), b"not a folder").expect(".hylla");
        let orch = board_server(&dir).await.with_working_dir(project.path());
        let settings = orch.settings_db().expect("settings");
        settings
            .seed_default_attachment_limits()
            .await
            .expect("limits");
        settings
            .seed_default_attachment_folder()
            .await
            .expect("folder");
        let elsewhere = tempfile::tempdir().expect("elsewhere");
        let shot = elsewhere.path().join("evidence.png");
        std::fs::write(&shot, b"\x89PNG\r\n\x1a\nelsewhere").expect("png");
        let shot = shot.to_str().expect("utf8").to_owned();

        let refused = orch
            .run_card_create(CardCreateParams {
                card_id: Some("copyfail".into()),
                author: "orchestrator".into(),
                column: "backlog".into(),
                title: "copyfail".into(),
                body: "b".into(),
                refs: Vec::new(),
                work_refs: Vec::new(),
                parent_card_id: None,
                attachments: vec![shot.clone()],
                to: Vec::new(),
                links: Vec::new(),
                ask: None,
            })
            .await
            .unwrap_err();
        assert_eq!(refused.code(), "attachment-copy-refused", "{refused:?}");
        let work = orch.work_for("hylla_card_create").expect("work");
        let card = work.id_for(WorkNodeKind::Card, "copyfail").expect("id");
        assert!(
            work.node(&card).await.is_err(),
            "a failed copy writes no card"
        );

        orch.run_card_create(CardCreateParams {
            card_id: Some("asks".into()),
            author: "orchestrator".into(),
            column: "backlog".into(),
            title: "asks".into(),
            body: "b".into(),
            refs: Vec::new(),
            work_refs: Vec::new(),
            parent_card_id: None,
            attachments: Vec::new(),
            to: Vec::new(),
            links: Vec::new(),
            ask: None,
        })
        .await
        .expect("a card to ask on");
        let refused = orch
            .run_question_ask(QuestionAskParams {
                card_id: "asks".into(),
                author: "orchestrator".into(),
                title: "Which shot?".into(),
                body: "which?".into(),
                refs: Vec::new(),
                work_refs: Vec::new(),
                attachments: vec![shot],
                to: Vec::new(),
                links: Vec::new(),
            })
            .await
            .unwrap_err();
        assert_eq!(refused.code(), "attachment-copy-refused", "{refused:?}");
        let board = orch
            .run_board_get(BoardGetParams {
                limit: None,
                include_archived: false,
                include_threads: Some(true),
                ..BoardGetParams::default()
            })
            .await
            .expect("board");
        let asks = board
            .cards
            .iter()
            .find(|c| c.card_id == "asks")
            .expect("card");
        assert!(
            asks.questions.is_empty(),
            "a failed copy writes no question: {:?}",
            asks.questions
        );
    }

    /// A write that fails after every item passed its checks stops the batch;
    /// the error names what landed and what never ran, item by item.
    #[tokio::test]
    async fn a_write_failing_midway_reports_exactly_which_items_landed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let orch = board_server(&dir).await;
        let work = orch.work_for(BOARD_BATCH).expect("work");
        let create = |key: &str| BoardBatchItem::Create {
            card_key: Some(key.into()),
            column: "backlog".into(),
            title: key.into(),
            body: "b".into(),
            refs: Vec::new(),
            work_refs: Vec::new(),
            parent_card_key: None,
            to: Vec::new(),
            links: Vec::new(),
            ask: None,
        };
        let mut plan = BoardPlan::default();
        let mut steps = Vec::new();
        for key in ["first", "second", "third"] {
            let item = create(key);
            let step = orch
                .plan_item(work, &mut plan, "orchestrator", item)
                .await
                .expect("every item passes its checks");
            steps.push((
                "hylla_card_create",
                serde_json::json!({}),
                Planned::Board(step),
            ));
        }
        // A rival claims the second key after the checks and before the write.
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Card,
                key: "second".into(),
                author: Author::new("rival").expect("author"),
                body: "rival".into(),
                to: Vec::new(),
            },
            &[],
        )
        .await
        .expect("rival");

        let err = orch
            .run_planned(BOARD_BATCH, work, &mut plan, steps)
            .await
            .unwrap_err();
        let CardToolError::BatchIncomplete {
            ref items,
            ref landed,
            ..
        } = err
        else {
            panic!("{err:?}");
        };
        let statuses: Vec<BatchItemStatus> = items.iter().map(|i| i.status).collect();
        assert_eq!(
            statuses,
            [
                BatchItemStatus::Landed,
                BatchItemStatus::Failed,
                BatchItemStatus::NotAttempted
            ]
        );
        assert_eq!(
            items[1].error.as_ref().expect("why").hylla_error,
            "already-exists"
        );
        assert_eq!(landed, "items landed: 0");
        assert!(err.to_string().contains("items landed: 0"), "{err}");
        let data = rmcp::ErrorData::from(err).data.expect("data");
        assert_eq!(data["hylla_error"], "batch-incomplete");
        assert_eq!(data["items"][2]["status"], "not_attempted");
        assert!(work.id_for(WorkNodeKind::Card, "third").is_ok());
        assert!(
            work.node(&work.id_for(WorkNodeKind::Card, "third").expect("id"))
                .await
                .is_err(),
            "an item after the failure never ran"
        );
    }

    /// Free cards on `work`, each in its column; the last `archived` ones are
    /// archived after they are made.
    async fn free_cards(work: &WorkGraph, cards: &[(&str, &str)], archived: &[&str]) {
        let author = || Author::new("orchestrator").expect("author");
        let cols = hylla_work::DeclaredColumns::new(["todo", "doing"]).expect("columns");
        for (key, column) in cards {
            let card = work
                .create_card(
                    hylla_work::NewCard {
                        key: (*key).into(),
                        author: author(),
                        title: (*key).into(),
                        column: (*column).into(),
                        body: format!("{key} body"),
                        to: Vec::new(),
                    },
                    &cols,
                )
                .await
                .expect("card");
            if archived.contains(key) {
                work.archive_card(&card, author()).await.expect("archive");
            }
        }
    }

    #[tokio::test]
    async fn card_key_node_id_runtime_control() {
        let dir = tempfile::tempdir().expect("tempdir");
        let orch = server(Some(work_graph(&dir).await), None).await;
        let bare = orch
            .run_card_get(get(CARD))
            .await
            .expect("bare key reads the real store");
        let full = orch
            .run_card_get(get(&bare.node_id))
            .await
            .expect_err("node id is not a card key");
        assert!(
            matches!(full, CardToolError::CardKeyIsNodeId { .. }),
            "{full:?}"
        );
        assert_eq!(
            orch.run_card_get(get(CARD))
                .await
                .expect("read remains unchanged")
                .node_id,
            bare.node_id
        );
    }

    #[tokio::test]
    async fn card_node_id_reports_wrong_shape_on_real_store() {
        let dir = tempfile::tempdir().expect("tempdir");
        let orch = server(Some(work_graph(&dir).await), None).await;
        let bare = orch.run_card_get(get(CARD)).await.expect("bare key");
        let err = orch
            .run_card_get(get(&bare.node_id))
            .await
            .expect_err("wrong shape");
        let wire = rmcp::ErrorData::from(err);
        assert_eq!(wire.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        assert_eq!(
            wire.data.as_ref().expect("data")["hylla_error"],
            "card-key-is-node-id"
        );
        assert!(
            wire.message
                .contains(&format!("this is a node id; pass the card key {CARD}")),
            "{wire:?}"
        );
    }

    #[tokio::test]
    async fn card_key_fields_refuse_node_ids_without_writing() {
        use serde_json::json;
        let dir = tempfile::tempdir().expect("tempdir");
        let orch = board_server(&dir).await;
        let bare = orch.run_card_get(get(CARD)).await.expect("real card");
        let node = &bare.node_id;
        let work = orch.work_for("test").expect("work");
        let before = work.head().await.expect("head").at();
        let read = orch
            .hylla_card_get_tool(Parameters(get(node)))
            .await
            .err()
            .expect("wrong shape");
        assert_eq!(
            read.data.expect("data")["hylla_error"],
            "card-key-is-node-id"
        );
        let filter = orch
            .run_board_get(BoardGetParams {
                card_ids: Some(vec![node.clone()]),
                ..BoardGetParams::default()
            })
            .await
            .expect_err("wrong filter");
        assert_eq!(filter.data()["field"], "card_ids[]");
        for (field, args) in [
            ("card_key", json!({"card_key": node})),
            ("cursor", json!({"card_key": CARD, "cursor": node})),
        ] {
            let err = orch
                .run_card_children(serde_json::from_value(args).expect("params"))
                .await
                .expect_err("wrong shape");
            assert_eq!(err.data()["field"], field);
        }
        for item in [
            json!({"op": "create", "card_key": node, "column": "backlog", "title": "t", "body": "b"}),
            json!({"op": "create", "card_key": "child", "parent_card_key": node, "column": "backlog", "title": "t", "body": "b"}),
            json!({"op": "move", "card_key": node, "column": "backlog"}),
            json!({"op": "archive", "card_key": node}),
            json!({"op": "unarchive", "card_key": node}),
            json!({"op": "ask", "card_key": node, "title": "t", "body": "b"}),
            json!({"op": "comment", "card_key": node, "body": "b"}),
            json!({"op": "outcome", "card_key": node, "body": "b"}),
            json!({"op": "attach", "card_key": node, "paths": []}),
        ] {
            let field = if item.get("parent_card_key").is_some() {
                "parent_card_key"
            } else {
                "card_key"
            };
            let err = orch
                .hylla_board_batch_tool(Parameters(BoardBatchParams {
                    author: "orch".into(),
                    items: vec![serde_json::from_value(item).expect("item")],
                }))
                .await
                .err()
                .expect("wrong shape");
            assert_eq!(err.code, rmcp::model::ErrorCode::INVALID_PARAMS);
            let data = err.data.expect("data");
            assert_eq!(data["hylla_error"], "card-key-is-node-id");
            assert_eq!(data["field"], field);
            assert_eq!(data["card_key"], CARD);
            assert_eq!(data["node_id"], *node);
            assert_eq!(data["batch_index"], 0);
            assert_eq!(work.head().await.expect("head").at(), before, "no write");
        }
        let links = vec![LinkWire {
            key: "target".into(),
            target: LinkTargetWire::Card {
                card_id: node.clone(),
            },
        }];
        let err = orch
            .wire_links("test", work, None, links)
            .await
            .err()
            .expect("nested wrong shape");
        assert_eq!(err.data()["field"], "links[].target.card_id");
        assert_eq!(work.head().await.expect("head").at(), before);
        for (field, named) in [
            ("card_id", "hylla_card_get"),
            ("card_key", "hylla_card_move"),
        ] {
            for caller in [BoardCaller::Orchestrator, BoardCaller::Agent(&pin())] {
                let err = reach(named, caller, Some(node)).expect_err("wrong shape");
                assert_eq!(err.data()["field"], field);
            }
        }
    }

    #[tokio::test]
    async fn card_key_single_tool_fields_refuse_before_mutation() {
        use serde_json::json;
        let dir = tempfile::tempdir().expect("tempdir");
        let orch = board_server(&dir).await;
        let agent = server(Some(work_graph_reopen(&dir).await), Some(pin())).await;
        let bare = orch.run_card_get(get(CARD)).await.expect("real card");
        let node = &bare.node_id;
        let before = orch
            .work_for("test")
            .expect("work")
            .head()
            .await
            .expect("head")
            .at();
        macro_rules! refuses {
            ($server:expr, $method:ident, $field:expr, $args:expr) => {{
                let err = $server
                    .$method(Parameters(serde_json::from_value($args).expect("params")))
                    .await
                    .err()
                    .expect("wrong shape");
                assert_eq!(err.code, rmcp::model::ErrorCode::INVALID_PARAMS, "{err:?}");
                let data = err.data.as_ref().expect("data");
                assert_eq!(data["hylla_error"], "card-key-is-node-id", "{err:?}");
                assert_eq!(data["field"], $field, "{err:?}");
                assert_eq!(data["card_key"], CARD, "{err:?}");
                assert_eq!(data["node_id"], *node, "{err:?}");
                assert_eq!(
                    orch.work_for("test")
                        .expect("work")
                        .head()
                        .await
                        .expect("head")
                        .at(),
                    before
                );
            }};
        }
        refuses!(
            agent,
            hylla_card_get_tool,
            "card_id",
            json!({"card_id": node})
        );
        refuses!(
            agent,
            hylla_card_ask_tool,
            "card_id",
            json!({"card_id": node, "agent_id": AGENT, "body": "b"})
        );
        refuses!(
            agent,
            hylla_card_batch_tool,
            "card_id",
            json!({"card_id": node, "agent_id": AGENT, "items": []})
        );
        for server in [&orch, &agent] {
            refuses!(
                server,
                hylla_card_comment_tool,
                "card_id",
                json!({"card_id": node, "author": "orch", "body": "b"})
            );
            refuses!(
                server,
                hylla_card_outcome_tool,
                "card_id",
                json!({"card_id": node, "author": "orch", "body": "b"})
            );
            refuses!(
                server,
                hylla_card_comment_tool,
                "card_key",
                json!({"card_key": node, "body": "b"})
            );
            refuses!(
                server,
                hylla_card_outcome_tool,
                "card_key",
                json!({"card_key": node, "body": "b"})
            );
        }
        refuses!(
            orch,
            hylla_card_create_tool,
            "card_id",
            json!({"card_id": node, "author": "orch", "column": "backlog", "title": "t", "body": "b"})
        );
        refuses!(
            orch,
            hylla_card_create_tool,
            "parent_card_id",
            json!({"card_id": "child", "parent_card_id": node, "author": "orch", "column": "backlog", "title": "t", "body": "b"})
        );
        refuses!(
            orch,
            hylla_card_move_tool,
            "card_key",
            json!({"card_key": node, "author": "orch", "column": "backlog"})
        );
        refuses!(
            orch,
            hylla_card_archive_tool,
            "card_key",
            json!({"card_key": node, "author": "orch"})
        );
        refuses!(
            orch,
            hylla_card_unarchive_tool,
            "card_key",
            json!({"card_key": node, "author": "orch"})
        );
        refuses!(
            orch,
            hylla_card_pin_tool,
            "card_key",
            json!({"card_key": node, "author": "orch", "pinned": true})
        );
        refuses!(
            orch,
            hylla_card_edit_tool,
            "card_key",
            json!({"card_key": node, "author": "orch", "body": "b"})
        );
        refuses!(
            orch,
            hylla_card_style_tool,
            "card_key",
            json!({"card_key": node, "author": "orch"})
        );
        refuses!(
            orch,
            hylla_card_reparent_tool,
            "card_key",
            json!({"card_key": node, "author": "orch", "parent_card_key": ""})
        );
        refuses!(
            orch,
            hylla_card_reparent_tool,
            "parent_card_key",
            json!({"card_key": CARD, "author": "orch", "parent_card_key": node})
        );
        refuses!(
            orch,
            hylla_card_history_tool,
            "card_key",
            json!({"card_key": node})
        );
        refuses!(
            orch,
            hylla_card_delete_tool,
            "card_key",
            json!({"card_key": node, "version": bare.version, "thread": []})
        );
        refuses!(
            orch,
            hylla_card_ack_tool,
            "card_key",
            json!({"card_key": node, "item_id": "unused"})
        );
        refuses!(
            orch,
            hylla_card_attach_tool,
            "card_key",
            json!({"card_key": node, "author": "orch", "paths": []})
        );
        refuses!(
            orch,
            hylla_question_ask_tool,
            "card_id",
            json!({"card_id": node, "author": "orch", "title": "t", "body": "b"})
        );
        let links = json!([{"key": "target", "target": {"kind": "card", "card_id": node}}]);
        refuses!(
            orch,
            hylla_card_comment_tool,
            "links[].target.card_id",
            json!({"card_key": CARD, "author": "orch", "body": "b", "links": links})
        );
        refuses!(
            orch,
            hylla_card_outcome_tool,
            "links[].target.card_id",
            json!({"card_key": CARD, "author": "orch", "body": "b", "links": links})
        );
        assert_eq!(
            orch.run_card_get(get(CARD))
                .await
                .expect("still readable")
                .node_id,
            *node
        );
    }

    #[test]
    fn card_key_shape_does_not_classify_arbitrary_slashes_or_other_node_fields() {
        for key in [
            "path/card/key",
            "hylla.work@main/card/",
            "hylla.work@main/card/key/extra",
            "card/key",
            "ordinary",
            "",
        ] {
            check_card_key("test", "card_key", key).expect("not a full work card id");
        }
        for key in ["hylla.work@main/card/key", "hylla.work@main/card/ключ"] {
            let err = check_card_key("test", "card_key", key).expect_err("typed work card id");
            assert_eq!(err.code(), "card-key-is-node-id");
        }
        let raw = "hylla.work@main/card/card-a";
        let refs = parse_work_refs(vec![raw.into()]);
        assert_eq!(refs, vec![super::super::search::parse_node_id(raw)]);
    }

    fn get(card_id: &str) -> CardGetParams {
        CardGetParams {
            card_id: card_id.into(),
            ..Default::default()
        }
    }

    /// The orchestrator's unpinned serve reads any one card: by its whole
    /// key, or by a prefix only one key starts with. A whole key wins over a
    /// longer key it begins, a prefix two keys share is refused naming both,
    /// and a key nothing starts with is not found.
    #[tokio::test]
    async fn the_orchestrator_reads_any_card_by_its_key_or_a_unique_prefix() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work_graph(&dir).await;
        free_cards(
            &work,
            &[
                ("7f3a9c01-aaaa", "todo"),
                ("7f3a9c01-bbbb", "todo"),
                ("c0ffee12-cccc", "doing"),
                ("abc", "todo"),
                ("abc-long", "todo"),
                ("gone-by", "todo"),
            ],
            &["gone-by"],
        )
        .await;
        let orch = server(Some(work), None).await;

        let whole = orch.run_card_get(get("c0ffee12-cccc")).await.expect("key");
        assert_eq!(whole.card_id, "c0ffee12-cccc");
        assert_eq!(whole.column.as_deref(), Some("doing"));
        assert_eq!(whole.body, "c0ffee12-cccc body");

        let short = orch.run_card_get(get("c0ffee12")).await.expect("prefix");
        assert_eq!(short.card_id, "c0ffee12-cccc", "the key it resolved to");
        assert_eq!(short.node_id, whole.node_id);

        let exact = orch.run_card_get(get("abc")).await.expect("exact");
        assert_eq!(exact.card_id, "abc", "a whole key wins over a longer one");
        let longer = orch.run_card_get(get("abc-l")).await.expect("longer");
        assert_eq!(longer.card_id, "abc-long");

        let archived = orch.run_card_get(get("gone")).await.expect("archived");
        assert!(archived.archived, "an archived card is still readable");

        let shared = orch.run_card_get(get("7f3a9c01")).await.unwrap_err();
        assert!(
            matches!(
                &shared,
                CardToolError::CardKeyAmbiguous { tool, prefix, matches }
                    if *tool == "hylla_card_get"
                        && prefix == "7f3a9c01"
                        && matches == &["7f3a9c01-aaaa", "7f3a9c01-bbbb"]
            ),
            "{shared:?}"
        );
        assert_eq!(shared.code(), "card-key-ambiguous");
        let data = rmcp::ErrorData::from(shared).data.expect("data");
        assert_eq!(data["card_id"], "7f3a9c01");
        assert_eq!(
            data["matches"],
            serde_json::json!(["7f3a9c01-aaaa", "7f3a9c01-bbbb"])
        );

        for missing in ["zz-nothing", "", " "] {
            let err = orch.run_card_get(get(missing)).await.unwrap_err();
            assert!(
                matches!(&err, CardToolError::CardNotFound { card_id, .. } if card_id == missing),
                "{missing:?}: {err:?}"
            );
        }
    }

    /// The orchestrator's read is still asked of [`reach`], so a rule placed
    /// there binds it on the key the prefix resolved to.
    #[tokio::test]
    async fn the_orchestrators_card_read_asks_reach_on_the_resolved_key() {
        let dir = tempfile::tempdir().expect("tempdir");
        let orch = server(Some(work_graph(&dir).await), None).await;
        reach_stand_in::refuse(Some(CARD));
        let err = orch.run_card_get(get("card-")).await.unwrap_err();
        reach_stand_in::refuse(None);
        assert!(is_stand_in(&err, "hylla_card_get"), "{err:?}");
    }

    /// A pinned agent keeps its pin: it reads its own card by its whole key
    /// and no other card, not even by a prefix of its own.
    #[tokio::test]
    async fn a_pinned_agent_reads_only_its_own_card() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work_graph(&dir).await;
        free_cards(&work, &[("card-b", "todo")], &[]).await;
        let pinned = server(Some(work), Some(pin())).await;

        assert_eq!(
            pinned.run_card_get(get(CARD)).await.expect("own").card_id,
            CARD
        );
        for other in ["card-b", "card-", "card"] {
            let err = pinned.run_card_get(get(other)).await.unwrap_err();
            assert!(
                matches!(
                    &err,
                    CardToolError::CardOutsidePin { card_id, pinned, .. }
                        if card_id == other && pinned == CARD
                ),
                "{other}: {err:?}"
            );
        }
    }

    /// A spawn bound by an authority tuple and pinned to no card is not the
    /// orchestrator, so it reads no card.
    #[tokio::test]
    async fn an_authority_bound_serve_with_no_card_reads_no_card() {
        let dir = tempfile::tempdir().expect("tempdir");
        let bound = authority_bound(work_graph(&dir).await).await;
        let err = bound.run_card_get(get(CARD)).await.unwrap_err();
        assert!(
            matches!(err, CardToolError::NotPinned { tool } if tool == "hylla_card_get"),
            "{err:?}"
        );
    }

    fn keys(board: &BoardOutput) -> Vec<&str> {
        board.cards.iter().map(|c| c.card_id.as_str()).collect()
    }

    /// The board read narrows by column, by card and by change, and says how
    /// many cards each filter left out, so a narrowed read is never mistaken
    /// for the whole board.
    #[tokio::test]
    async fn the_board_read_filters_and_reports_what_it_left_out() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work_graph(&dir).await;
        free_cards(
            &work,
            &[
                ("t1", "todo"),
                ("t2", "todo"),
                ("d1", "doing"),
                ("arch", "todo"),
            ],
            &["arch"],
        )
        .await;
        let orch = server(Some(work), None).await;
        let read = |params: BoardGetParams| orch.run_board_get(params);

        let all = read(BoardGetParams::default()).await.expect("board");
        assert_eq!(keys(&all), [CARD, "d1", "t1", "t2"]);
        assert_eq!(
            all.filtered,
            BoardFilterReport {
                on_board: Some(5),
                archived: Some(1),
                threads_omitted: true,
                ..BoardFilterReport::default()
            }
        );
        let since = all.cards.iter().map(|c| c.updated_seq).max().expect("seq");
        let t2_before = all.cards.iter().find(|c| c.card_id == "t2").expect("t2");
        assert!(t2_before.created_seq <= t2_before.updated_seq);

        orch.run_card_note(
            "hylla_card_comment",
            WorkNodeKind::Comment,
            CardNoteParams {
                card_key: Some("t2".into()),
                author: Some("orchestrator".into()),
                body: "moved on".into(),
                ..CardNoteParams::default()
            },
        )
        .await
        .expect("comment");

        let changed = read(BoardGetParams {
            changed_since: Some(since),
            include_threads: Some(true),
            ..BoardGetParams::default()
        })
        .await
        .expect("changed");
        assert_eq!(keys(&changed), ["t2"]);
        assert_eq!(changed.filtered.unchanged, 3);
        assert!(changed.cards[0].updated_seq > since);
        assert_eq!(changed.cards[0].created_seq, t2_before.created_seq);
        assert_eq!(changed.cards[0].comments.len(), 1);

        let doing = read(BoardGetParams {
            columns: Some(vec!["doing".into()]),
            ..BoardGetParams::default()
        })
        .await
        .expect("doing");
        assert_eq!(keys(&doing), ["d1"]);
        assert_eq!(doing.filtered.archived, Some(1));
        assert_eq!(doing.filtered.not_in_columns, 3, "{:?}", doing.filtered);

        let none = read(BoardGetParams {
            columns: Some(Vec::new()),
            ..BoardGetParams::default()
        })
        .await
        .expect("no column");
        assert!(none.cards.is_empty(), "an empty list names no column");
        assert_eq!(none.filtered.not_in_columns, 4);

        let named = read(BoardGetParams {
            card_ids: Some(vec!["d1".into(), "t1".into()]),
            ..BoardGetParams::default()
        })
        .await
        .expect("named");
        assert_eq!(keys(&named), ["d1", "t1"]);
        assert_eq!(named.filtered.on_board, None);
        assert_eq!(named.filtered.archived, None);

        let archived_named = read(BoardGetParams {
            card_ids: Some(vec!["arc".into()]),
            include_archived: true,
            ..BoardGetParams::default()
        })
        .await
        .expect("an archived card by prefix");
        assert_eq!(keys(&archived_named), ["arch"]);

        let shared = read(BoardGetParams {
            card_ids: Some(vec!["t".into()]),
            ..BoardGetParams::default()
        })
        .await
        .unwrap_err();
        assert_eq!(shared.code(), "card-key-ambiguous", "{shared:?}");
        let unknown = read(BoardGetParams {
            card_ids: Some(vec!["nope".into()]),
            ..BoardGetParams::default()
        })
        .await
        .unwrap_err();
        assert!(
            matches!(&unknown, CardToolError::CardNotFound { card_id, .. } if card_id == "nope"),
            "{unknown:?}"
        );

        let slim = read(BoardGetParams {
            card_ids: Some(vec!["t2".into()]),
            include_threads: Some(false),
            ..BoardGetParams::default()
        })
        .await
        .expect("slim");
        assert!(slim.filtered.threads_omitted);
        let t2 = &slim.cards[0];
        assert!(t2.comments.is_empty() && t2.questions.is_empty() && t2.outcomes.is_empty());
        assert_eq!(
            t2.counts,
            ThreadCounts {
                comments: 1,
                ..ThreadCounts::default()
            }
        );
        let wire = serde_json::to_value(&slim).expect("json");
        assert_eq!(wire["filtered"]["threads_omitted"], true, "{wire}");

        let capped = read(BoardGetParams {
            columns: Some(vec!["todo".into()]),
            limit: Some(1),
            ..BoardGetParams::default()
        })
        .await
        .expect("capped");
        assert_eq!(keys(&capped), ["t1"]);
        assert!(capped.truncated);
        assert_eq!(capped.filtered.cut_by_limit, 1);
    }

    /// A card read and a board read leave the thread out unless the caller
    /// asks for it: one card's thread can be far larger than the card, and an
    /// agent rarely needs all of it. Omitted and `false` read alike: the
    /// card's own text and counts stay and the reply says the thread was left
    /// out; `true` returns the thread.
    #[tokio::test]
    async fn card_and_board_reads_leave_threads_out_unless_asked() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work_graph(&dir).await;
        free_cards(&work, &[("t2", "todo")], &[]).await;
        let orch = server(Some(work), None).await;
        orch.run_card_note(
            "hylla_card_comment",
            WorkNodeKind::Comment,
            CardNoteParams {
                card_key: Some("t2".into()),
                author: Some("orchestrator".into()),
                body: "the thread's comment".into(),
                ..CardNoteParams::default()
            },
        )
        .await
        .expect("comment");
        let one_comment = ThreadCounts {
            comments: 1,
            ..ThreadCounts::default()
        };

        for (what, include_threads) in [("omitted", None), ("false", Some(false))] {
            let card = orch
                .run_card_get(CardGetParams {
                    card_id: "t2".into(),
                    include_threads,
                    ..Default::default()
                })
                .await
                .expect("card");
            assert!(card.threads_omitted, "{what}: {card:?}");
            assert!(card.comments.is_empty(), "{what}: {card:?}");
            assert_eq!(card.counts, one_comment, "{what}");
            let wire = serde_json::to_value(&card).expect("json");
            assert_eq!(wire["threads_omitted"], true, "{what}: {wire}");
            assert!(
                !wire.to_string().contains("the thread's comment"),
                "{what}: {wire}"
            );

            let board = orch
                .run_board_get(BoardGetParams {
                    card_ids: Some(vec!["t2".into()]),
                    include_threads,
                    ..BoardGetParams::default()
                })
                .await
                .expect("named board");
            assert!(board.filtered.threads_omitted, "{what}: {board:?}");
            assert!(board.cards[0].comments.is_empty(), "{what}");
            assert_eq!(board.cards[0].counts, one_comment, "{what}");

            let whole = orch
                .run_board_get(BoardGetParams {
                    include_threads,
                    ..BoardGetParams::default()
                })
                .await
                .expect("whole board");
            assert!(whole.filtered.threads_omitted, "{what}: {whole:?}");
            let t2 = whole.cards.iter().find(|c| c.card_id == "t2").expect("t2");
            assert!(t2.comments.is_empty(), "{what}");
            assert_eq!(t2.counts, one_comment, "{what}");
        }

        let card = orch
            .run_card_get(CardGetParams {
                card_id: "t2".into(),
                include_threads: Some(true),
                ..Default::default()
            })
            .await
            .expect("card with its thread");
        assert!(!card.threads_omitted, "{card:?}");
        assert_eq!(card.comments.len(), 1, "{card:?}");
        assert_eq!(card.comments[0].body, "the thread's comment");
        let wire = serde_json::to_value(&card).expect("json");
        assert!(wire.get("threads_omitted").is_none(), "{wire}");

        let board = orch
            .run_board_get(BoardGetParams {
                card_ids: Some(vec!["t2".into()]),
                include_threads: Some(true),
                ..BoardGetParams::default()
            })
            .await
            .expect("named board with threads");
        assert!(!board.filtered.threads_omitted, "{board:?}");
        assert_eq!(board.cards[0].comments.len(), 1, "{board:?}");
        let whole = orch
            .run_board_get(BoardGetParams {
                include_threads: Some(true),
                ..BoardGetParams::default()
            })
            .await
            .expect("whole board with threads");
        assert!(!whole.filtered.threads_omitted, "{whole:?}");
        let t2 = whole.cards.iter().find(|c| c.card_id == "t2").expect("t2");
        assert_eq!(t2.comments.len(), 1, "{t2:?}");
    }

    /// The served board schema offers every filter and requires none, so the
    /// call every existing reader makes still reads the whole board.
    #[test]
    fn the_board_schema_offers_the_filters_and_requires_none() {
        let tools = HyllaServer::combined_tool_router().list_all();
        let tool = tools
            .iter()
            .find(|t| t.name.as_ref() == "hylla_board_get")
            .expect("served");
        let schema = serde_json::to_value(&*tool.input_schema).expect("schema");
        for arg in [
            "columns",
            "card_ids",
            "changed_since",
            "include_threads",
            "include_archived",
            "limit",
        ] {
            assert!(schema["properties"].get(arg).is_some(), "{arg}: {schema}");
        }
        assert!(
            schema
                .get("required")
                .is_none_or(|r| r.as_array().is_some_and(Vec::is_empty)),
            "{schema}"
        );
    }

    async fn work_graph_reopen(dir: &tempfile::TempDir) -> WorkGraph {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
        let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
        WorkGraph::open_at(&path, &cascade).await.expect("reopen")
    }

    /// Public answer-time words remain authoritative after later public edits.
    #[tokio::test]
    async fn card_get_preserves_public_answer_time_automatic_question_words() {
        let dir = tempfile::tempdir().unwrap();
        let orch = board_server(&dir).await;
        orch_card(&orch, "edited-question", "Original choice").await;
        let work = work_graph_reopen(&dir).await;
        let id = work.id_for(WorkNodeKind::Card, "edited-question").unwrap();
        let card = work.node(&id).await.unwrap();
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).unwrap());
        let limits = WorkLimits::resolve(&cascade).unwrap();
        let question = work
            .ask_about_card(&card, Author::new("orchestrator").unwrap(), &limits, None)
            .await
            .unwrap();
        orch.run_card_edit(CardEditParams {
            card_key: "edited-question".into(),
            author: "orchestrator".into(),
            version: None,
            title: Some("Current choice".into()),
            body: Some(String::new()),
            links: None,
            to: None,
            editors: None,
            make_project_owned: false,
        })
        .await
        .unwrap();
        let read = orch
            .run_card_get(CardGetParams {
                card_id: "edited-question".into(),
                include_threads: Some(true),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(read.questions[0].title.as_deref(), Some("Current choice"));
        assert_eq!(read.questions[0].body, "Current choice");
        let entry = orch
            .run_board_entry_get(BoardEntryGetParams {
                entry_id: question.id.to_string(),
            })
            .await
            .unwrap();
        assert_eq!(entry.entry.title.as_deref(), Some("Current choice"));
        assert_eq!(entry.entry.entry.body, "Current choice");
        work.answer(&question, Author::new("orchestrator").unwrap(), "yes")
            .await
            .unwrap();
        orch.run_card_edit(CardEditParams {
            card_key: "edited-question".into(),
            author: "orchestrator".into(),
            version: None,
            title: Some("Later choice".into()),
            body: Some("Later text".into()),
            links: None,
            to: None,
            editors: None,
            make_project_owned: false,
        })
        .await
        .unwrap();
        let answered = orch
            .run_card_get(CardGetParams {
                card_id: "edited-question".into(),
                include_threads: Some(true),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(
            answered.questions[0].title.as_deref(),
            Some("Current choice")
        );
        assert_eq!(answered.questions[0].body, "Current choice");
        let entry = orch
            .run_board_entry_get(BoardEntryGetParams {
                entry_id: question.id.to_string(),
            })
            .await
            .unwrap();
        assert_eq!(entry.entry.title.as_deref(), Some("Current choice"));
        assert_eq!(entry.entry.entry.body, "Current choice");
    }

    /// A card read lists its comments, outcomes and a question's answers in
    /// the order they were written, as the board read does. Each key sorts
    /// before the one written ahead of it, so id order is the reverse.
    #[tokio::test]
    async fn card_get_lists_the_thread_in_written_order() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work_graph(&dir).await;
        let card = work.id_for(WorkNodeKind::Card, CARD).expect("card id");
        let author = || Author::new("orchestrator").expect("author");
        let write = |kind: WorkNodeKind, key: &'static str, to: (WorkEdgeKind, NodeId)| {
            let work = &work;
            async move {
                work.create(
                    NewWorkNode {
                        kind,
                        key: key.to_owned(),
                        author: author(),
                        body: key.to_owned(),
                        to: Vec::new(),
                    },
                    &[to],
                )
                .await
                .expect("written")
            }
        };
        let question = write(
            WorkNodeKind::Question,
            "question",
            (WorkEdgeKind::On, card.clone()),
        )
        .await;
        for key in ["zz-comment", "mm-comment", "aa-comment"] {
            write(WorkNodeKind::Comment, key, (WorkEdgeKind::On, card.clone())).await;
        }
        for key in ["zz-outcome", "aa-outcome"] {
            write(WorkNodeKind::Outcome, key, (WorkEdgeKind::On, card.clone())).await;
        }
        for key in ["zz-answer", "aa-answer"] {
            write(
                WorkNodeKind::Answer,
                key,
                (WorkEdgeKind::Answers, question.id.clone()),
            )
            .await;
        }

        let read = server(Some(work_graph_reopen(&dir).await), None)
            .await
            .run_card_get(CardGetParams {
                card_id: CARD.into(),
                include_threads: Some(true),
                ..Default::default()
            })
            .await
            .expect("card");
        let bodies = |entries: &[WorkEntryDto]| -> Vec<String> {
            entries.iter().map(|e| e.body.clone()).collect()
        };
        assert_eq!(
            bodies(&read.comments),
            ["zz-comment", "mm-comment", "aa-comment"]
        );
        assert_eq!(bodies(&read.outcomes), ["zz-outcome", "aa-outcome"]);
        assert_eq!(read.questions.len(), 1, "{:?}", read.questions);
        assert_eq!(
            bodies(&read.questions[0].answers),
            ["zz-answer", "aa-answer"]
        );
    }

    /// A column a removal marked and did not finish refuses a card created or
    /// moved into it with its own code, naming the column, that a removal is
    /// running or was interrupted, and how to finish it; never as a column
    /// the board does not declare, which it still does. Removing the column
    /// again finishes it.
    #[tokio::test]
    async fn a_column_a_removal_marked_answers_column_being_removed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let orch = board_server(&dir).await;
        orch_card(&orch, "mover", "The mover").await;
        let work = orch.work_graph().expect("work");
        let settings = orch.settings_db().expect("settings");
        settings
            .board_column_add("spare", Some("Spare"))
            .await
            .expect("add spare");
        let declared = hylla_work::board_columns(settings)
            .await
            .expect("columns")
            .get("spare")
            .expect("spare is declared")
            .uuid
            .clone();
        // A removal that marked the column and stopped there.
        work.mark_column_removal(
            "spare",
            &declared,
            &Author::new("orchestrator").expect("author"),
        )
        .await
        .expect("mark");
        let created = orch
            .run_card_create(CardCreateParams {
                card_id: Some("arrival".into()),
                author: "orchestrator".into(),
                column: "spare".into(),
                title: "The arrival".into(),
                body: "b".into(),
                refs: Vec::new(),
                work_refs: Vec::new(),
                parent_card_id: None,
                attachments: Vec::new(),
                to: Vec::new(),
                links: Vec::new(),
                ask: None,
            })
            .await
            .expect_err("the column is being removed");
        let moved = orch
            .run_card_move(CardMoveParams {
                card_key: "mover".into(),
                author: "orchestrator".into(),
                column: "spare".into(),
                position: None,
                ask: None,
            })
            .await
            .expect_err("the column is being removed");
        for (what, err) in [("create", created), ("move", moved)] {
            assert_eq!(err.code(), "column-being-removed", "{what}: {err:?}");
            let message = err.to_string();
            for words in [
                "spare",
                "being removed",
                "interrupted",
                "remove the column again",
            ] {
                assert!(message.contains(words), "{what}: {words:?} in {message}");
            }
            let wire = rmcp::ErrorData::from(err);
            assert_eq!(wire.code, rmcp::model::ErrorCode::INVALID_PARAMS, "{what}");
            assert_eq!(wire.data.expect("data")["column"], "spare", "{what}");
        }
        hylla_work::Board::new(work, settings)
            .remove_column("spare", &Author::new("orchestrator").expect("author"))
            .await
            .expect("removing it again finishes it");
        assert!(
            hylla_work::board_columns(settings)
                .await
                .expect("columns")
                .get("spare")
                .is_err(),
            "the column is gone"
        );
    }

    /// A board card made by the orchestrator, keyed `key`.
    async fn orch_card(orch: &HyllaServer, key: &str, title: &str) {
        orch.run_card_create(CardCreateParams {
            card_id: Some(key.into()),
            author: "orchestrator".into(),
            column: "backlog".into(),
            title: title.into(),
            body: "b".into(),
            refs: Vec::new(),
            work_refs: Vec::new(),
            parent_card_id: None,
            attachments: Vec::new(),
            to: Vec::new(),
            links: Vec::new(),
            ask: None,
        })
        .await
        .expect("card");
    }

    /// An author name is taken only from the declared characters: a name
    /// that looks like the person's through a look-alike or an invisible
    /// character, or any other outside them, is refused before anything is
    /// written, naming the character; a name inside them is taken.
    #[tokio::test]
    async fn an_author_name_outside_the_declared_characters_is_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let orch = board_server(&dir).await;
        orch_card(&orch, "x", "X").await;
        let work = orch.work_graph().expect("work");
        let before = work.high_water().await.expect("high water");
        let comment = |author: &str| {
            orch.run_card_note(
                "hylla_card_comment",
                WorkNodeKind::Comment,
                CardNoteParams {
                    card_key: Some("x".into()),
                    author: Some(author.to_owned()),
                    body: "b".into(),
                    ..CardNoteParams::default()
                },
            )
        };
        for (name, bad) in [
            ("d\u{0435}veloper", '\u{0435}'),
            ("developer\u{200b}", '\u{200b}'),
            ("\u{200b}orchestrator", '\u{200b}'),
            ("Orchestrator", 'O'),
            ("orch estrator", ' '),
            ("orch\u{202e}rtsehcro", '\u{202e}'),
        ] {
            let err = comment(name)
                .await
                .expect_err(&format!("{name:?} is refused"));
            assert_eq!(err.code(), "name-invalid", "{name:?}: {err}");
            let said = err.to_string();
            assert!(
                said.contains(&format!("U+{:04X}", u32::from(bad))),
                "{name:?}: the refusal names the character: {said}"
            );
        }
        assert_eq!(
            work.high_water().await.expect("high water"),
            before,
            "nothing was written"
        );
        comment("builder-2.lane_a")
            .await
            .expect("a name inside the declared characters is taken");
    }

    /// A board read while cards are deleted reads one consistent board: a
    /// card deleted after the read began is either all there or not there,
    /// never a "node not found" half way through.
    #[tokio::test]
    async fn a_board_read_racing_deletes_reads_one_consistent_board() {
        const CARDS: usize = 40;
        let dir = tempfile::tempdir().expect("tempdir");
        let orch = board_server(&dir).await;
        for i in 0..CARDS {
            orch_card(&orch, &format!("c{i:02}"), &format!("Card {i}")).await;
            orch.run_card_note(
                "hylla_card_comment",
                WorkNodeKind::Comment,
                CardNoteParams {
                    card_key: Some(format!("c{i:02}")),
                    author: Some("orchestrator".into()),
                    body: "a thread entry".into(),
                    ..CardNoteParams::default()
                },
            )
            .await
            .expect("comment");
        }
        let keys: Vec<String> = (0..CARDS).map(|i| format!("c{i:02}")).collect();
        let work = orch.work_graph().expect("work");
        let done = std::sync::atomic::AtomicBool::new(false);
        let deleting = async {
            for i in 0..CARDS {
                let id = work
                    .id_for(WorkNodeKind::Card, &format!("c{i:02}"))
                    .expect("id");
                let card = work.node(&id).await.expect("card");
                work.delete_card(&card).await.expect("delete");
                tokio::task::yield_now().await;
            }
            done.store(true, std::sync::atomic::Ordering::SeqCst);
        };
        let reading = async {
            let mut reads = 0usize;
            let mut failures = Vec::new();
            while !done.load(std::sync::atomic::Ordering::SeqCst) {
                match orch.run_board_get(BoardGetParams::default()).await {
                    Ok(board) => {
                        for card in board.cards.iter().filter(|c| keys.contains(&c.card_id)) {
                            assert!(card.counts.comments >= 1, "{}: half a thread", card.card_id);
                        }
                    }
                    Err(e) => failures.push(e.to_string()),
                }
                reads += 1;
            }
            (reads, failures)
        };
        let ((), (reads, failures)) = tokio::join!(deleting, reading);
        assert!(reads > 0, "no read ran while cards were deleted");
        assert!(
            failures.is_empty(),
            "{} of {reads} reads failed, first: {}",
            failures.len(),
            failures[0]
        );
    }

    /// A card deleted after its read took its view reads as it was when the
    /// view was taken: the card with its whole thread, never a "node not
    /// found" half way through. The delete lands between the view and every
    /// read from it, so any part read from a second, later view finds the
    /// card gone and turns this test red, every run.
    #[tokio::test]
    async fn a_card_deleted_after_its_read_took_its_view_reads_whole() {
        let dir = tempfile::tempdir().expect("tempdir");
        let orch = board_server(&dir).await;
        orch_card(&orch, "c00", "Card 0").await;
        orch.run_card_note(
            "hylla_card_comment",
            WorkNodeKind::Comment,
            CardNoteParams {
                card_key: Some("c00".into()),
                author: Some("orchestrator".into()),
                body: "a thread entry".into(),
                ..CardNoteParams::default()
            },
        )
        .await
        .expect("comment");
        let work = orch.work_graph().expect("work");
        let id = work.id_for(WorkNodeKind::Card, "c00").expect("id");
        let deleted = std::sync::atomic::AtomicBool::new(false);
        let read = orch
            .card_get_after_view(
                CardGetParams {
                    card_id: "c00".into(),
                    include_threads: Some(true),
                    ..Default::default()
                },
                || async {
                    let card = work.node(&id).await.expect("card");
                    work.delete_card(&card).await.expect("delete");
                    deleted.store(true, std::sync::atomic::Ordering::SeqCst);
                },
            )
            .await;
        assert!(
            deleted.load(std::sync::atomic::Ordering::SeqCst),
            "the delete ran inside the read"
        );
        let card = read.expect("the card as its view saw it");
        assert!(
            card.comments.len() == 1 && card.counts.comments == 1,
            "{}: half a thread",
            card.card_id
        );
        // The delete landed: a read now finds no card.
        assert!(
            matches!(
                orch.run_card_get(CardGetParams {
                    card_id: "c00".into(),
                    ..Default::default()
                })
                .await,
                Err(CardToolError::CardNotFound { .. })
            ),
            "the card is gone after the delete"
        );
    }

    /// No board tool writes as the system or the person. The
    /// person writes only in the app, on the phone or with the command line,
    /// so an agent's write never passes for theirs. Each call is refused
    /// with nothing written.
    #[tokio::test]
    async fn the_person_never_writes_through_the_board_tools() {
        use futures::FutureExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let orch = board_server(&dir).await;
        orch_card(&orch, "x", "X").await;
        let asked = orch
            .run_question_ask(QuestionAskParams {
                card_id: "x".into(),
                author: "orchestrator".into(),
                title: "Q?".into(),
                body: "q".into(),
                refs: Vec::new(),
                work_refs: Vec::new(),
                attachments: Vec::new(),
                to: Vec::new(),
                links: Vec::new(),
            })
            .await
            .expect("ask");
        let work = orch.work_graph().expect("work");
        let before = work.high_water().await.expect("high water");
        orch.settings_db()
            .expect("settings")
            .setting_set(
                hylla_settings::BOARD_ALIASES_KEY,
                &serde_json::json!({"aliases": {"developer": "person"}}),
            )
            .await
            .expect("rename");
        for (person, code) in [
            ("system", "author-is-system"),
            ("person", "author-is-the-person"),
            ("developer", "author-is-the-person"),
            ("Developer", "author-is-the-person"),
            (" developer ", "author-is-the-person"),
        ] {
            let by = || person.to_owned();
            let note = || CardNoteParams {
                card_key: Some("x".into()),
                author: Some(by()),
                body: "b".into(),
                ..CardNoteParams::default()
            };
            let calls: Vec<(
                &str,
                futures::future::LocalBoxFuture<'_, Result<(), CardToolError>>,
            )> = vec![
                (
                    "hylla_card_comment",
                    orch.run_card_note("hylla_card_comment", WorkNodeKind::Comment, note())
                        .map(|r| r.map(drop))
                        .boxed_local(),
                ),
                (
                    "hylla_card_outcome",
                    orch.run_card_note("hylla_card_outcome", WorkNodeKind::Outcome, note())
                        .map(|r| r.map(drop))
                        .boxed_local(),
                ),
                (
                    "hylla_card_create",
                    orch.run_card_create(CardCreateParams {
                        card_id: Some("y".into()),
                        author: by(),
                        column: "backlog".into(),
                        title: "Y".into(),
                        body: "b".into(),
                        refs: Vec::new(),
                        work_refs: Vec::new(),
                        parent_card_id: None,
                        attachments: Vec::new(),
                        to: Vec::new(),
                        links: Vec::new(),
                        ask: None,
                    })
                    .map(|r| r.map(drop))
                    .boxed_local(),
                ),
                (
                    "hylla_card_move",
                    orch.run_card_move(CardMoveParams {
                        card_key: "x".into(),
                        author: by(),
                        column: "ready".into(),
                        position: None,
                        ask: None,
                    })
                    .map(|r| r.map(drop))
                    .boxed_local(),
                ),
                (
                    "hylla_card_pin",
                    orch.run_card_pin(CardPinParams {
                        card_key: "x".into(),
                        author: by(),
                        pinned: true,
                    })
                    .map(|r| r.map(drop))
                    .boxed_local(),
                ),
                (
                    "hylla_card_patch",
                    orch.run_card_patch(CardPatchParams {
                        card_key: "x".into(),
                        author: by(),
                        version: "unused".into(),
                        title: Some("Patched".into()),
                        ops: vec![],
                        links_add: vec![],
                        links_remove: vec![],
                    })
                    .map(|r| r.map(drop))
                    .boxed_local(),
                ),
                (
                    "hylla_card_edit",
                    orch.run_card_edit(CardEditParams {
                        card_key: "x".into(),
                        author: by(),
                        version: None,
                        title: Some("X2".into()),
                        body: None,
                        links: None,
                        to: None,
                        editors: None,
                        make_project_owned: false,
                    })
                    .map(|r| r.map(drop))
                    .boxed_local(),
                ),
                (
                    "hylla_card_style",
                    orch.run_card_style(CardStyleParams {
                        card_key: "x".into(),
                        author: by(),
                        kind: None,
                        colour: Some("red".into()),
                    })
                    .map(|r| r.map(drop))
                    .boxed_local(),
                ),
                (
                    "hylla_card_archive",
                    orch.run_card_archive(
                        "hylla_card_archive",
                        true,
                        CardArchiveParams {
                            card_key: "x".into(),
                            author: by(),
                            archive_reach: None,
                        },
                    )
                    .map(|r| r.map(drop))
                    .boxed_local(),
                ),
                (
                    "hylla_card_attach",
                    orch.run_card_attach(CardAttachParams {
                        card_key: "x".into(),
                        target_id: None,
                        author: by(),
                        paths: vec!["/nonexistent/never-probed.png".into()],
                    })
                    .map(|r| r.map(drop))
                    .boxed_local(),
                ),
                (
                    "hylla_question_ask",
                    orch.run_question_ask(QuestionAskParams {
                        card_id: "x".into(),
                        author: by(),
                        title: "t".into(),
                        body: "b".into(),
                        refs: Vec::new(),
                        work_refs: Vec::new(),
                        attachments: Vec::new(),
                        to: Vec::new(),
                        links: Vec::new(),
                    })
                    .map(|r| r.map(drop))
                    .boxed_local(),
                ),
                (
                    "hylla_question_answer",
                    orch.run_question_answer(QuestionAnswerParams {
                        question_id: asked.node_id.clone(),
                        author: by(),
                        body: "yes".into(),
                        follow_up: None,
                        links: Vec::new(),
                    })
                    .map(|r| r.map(drop))
                    .boxed_local(),
                ),
                (
                    "hylla_board_batch",
                    orch.run_board_batch(BoardBatchParams {
                        author: by(),
                        items: vec![BoardBatchItem::Move {
                            card_key: "x".into(),
                            column: "ready".into(),
                            position: None,
                            ask: None,
                        }],
                    })
                    .map(|r| r.map(drop))
                    .boxed_local(),
                ),
                (
                    "hylla_board_column_change",
                    orch.run_board_column_change(BoardColumnChangeParams {
                        change: ColumnChangeWire::Hide {
                            name: "backlog".into(),
                        },
                        approved_by: asked.node_id.clone(),
                        author: by(),
                    })
                    .map(|r| r.map(drop))
                    .boxed_local(),
                ),
            ];
            for (tool, call) in calls {
                let err = call
                    .await
                    .expect_err(&format!("{tool} as {person:?} is refused"));
                assert_eq!(err.code(), code, "{tool}: {err}");
            }
        }
        assert_eq!(
            work.high_water().await.expect("high water"),
            before,
            "nothing was written"
        );
    }

    /// A push says what the entry is in the words the person gave its label,
    /// and follows them when the person changes them.
    #[tokio::test]
    async fn a_push_names_the_label_in_the_persons_words() {
        let dir = tempfile::tempdir().expect("tempdir");
        let orch = board_server(&dir).await;
        orch_card(&orch, "x", "Ship it").await;
        let work = orch.work_graph().expect("work");
        let title = || async {
            let mut plan = BoardPlan::default();
            orch.plan_note(
                work,
                &mut plan,
                "hylla_card_comment",
                WorkNodeKind::Comment,
                "orchestrator",
                "x".into(),
                "b".into(),
                false,
                Some("note".into()),
                None,
                Vec::new(),
            )
            .await
            .expect("note")
            .push_title()
        };
        assert_eq!(title().await, "Note: Ship it");
        orch.settings_db()
            .expect("settings")
            .board_tag_declare(
                hylla_settings::BoardTags::EntryLabels,
                "note",
                Some("FYI"),
                None,
            )
            .await
            .expect("relabel");
        assert_eq!(title().await, "FYI: Ship it");
    }

    /// An escalation given no label is pushed under the board's escalation
    /// label, in the person's words for it, and follows them when they
    /// change; with that label gone, the escalation is refused naming the
    /// labels the board has. No word of the title is compiled.
    #[tokio::test]
    async fn an_escalations_push_names_the_declared_escalation_label() {
        let dir = tempfile::tempdir().expect("tempdir");
        let orch = board_server(&dir).await;
        orch_card(&orch, "x", "Ship it").await;
        let work = orch.work_graph().expect("work");
        let escalate = || async {
            let mut plan = BoardPlan::default();
            orch.plan_note(
                work,
                &mut plan,
                "hylla_card_comment",
                WorkNodeKind::Comment,
                "orchestrator",
                "x".into(),
                "b".into(),
                true,
                None,
                None,
                Vec::new(),
            )
            .await
        };
        let settings = orch.settings_db().expect("settings");
        settings
            .board_tag_declare(
                hylla_settings::BoardTags::EntryLabels,
                hylla_settings::ESCALATION_ENTRY_LABEL,
                Some("Needs you now"),
                None,
            )
            .await
            .expect("relabel");
        assert_eq!(
            escalate().await.expect("escalation").push_title(),
            "Needs you now: Ship it"
        );
        settings
            .board_tag_remove(
                hylla_settings::BoardTags::EntryLabels,
                hylla_settings::ESCALATION_ENTRY_LABEL,
            )
            .await
            .expect("remove the label");
        let Err(refused) = escalate().await else {
            panic!("an escalation with no declared label went through");
        };
        let said = refused.to_string();
        assert!(
            said.contains("escalation") && said.contains("Note"),
            "{said}"
        );
    }

    /// A card's words are its maker's: another writer's edit is refused with
    /// its own code, and a send naming no one has a code of its own too.
    #[tokio::test]
    async fn a_refused_edit_or_send_names_its_own_code() {
        let dir = tempfile::tempdir().expect("tempdir");
        let orch = board_server(&dir).await;
        orch_card(&orch, "x", "Board tidy").await;
        let err = orch
            .run_card_edit(CardEditParams {
                card_key: "x".into(),
                author: "builder".into(),
                version: None,
                title: Some("Taken over".into()),
                body: None,
                links: None,
                to: None,
                editors: None,
                make_project_owned: false,
            })
            .await
            .expect_err("not the maker");
        assert_eq!(err.code(), "not-the-author", "{err}");
        assert!(
            err.to_string()
                .contains("Only orchestrator, who made this card"),
            "{err}"
        );
        let none = CardToolError::NotAllowed {
            tool: "hylla_card_move",
            source: Box::new(BoardControlError::NoRecipients {
                title: "Board tidy".into(),
                column: "Drafts".into(),
            }),
        };
        assert_eq!(none.code(), "no-recipients");
    }

    #[tokio::test]
    async fn project_owned_between_archive_check_and_write_is_no_longer_mine() {
        let dir = tempfile::tempdir().unwrap();
        let server =
            board_server(&dir)
                .await
                .with_board_channel(crate::board_channel::BoardChannel::new(
                    std::time::Duration::from_secs(1),
                    Author::new("orchestrator").unwrap(),
                    None,
                ));
        orch_card(&server, "terms", "Glossary").await;
        let work = server.work_graph().unwrap();
        let step = server
            .plan_archive(
                work,
                &mut BoardPlan::default(),
                "hylla_card_archive",
                true,
                CardArchiveParams {
                    author: "orchestrator".into(),
                    card_key: "terms".into(),
                    archive_reach: Some(ArchiveReach::Own),
                },
            )
            .await
            .unwrap();
        let card = work.node(&work.card_id_named("terms")).await.unwrap();
        Board::new(work, server.settings_db().unwrap())
            .make_project_owned(&card, &Author::new("developer").unwrap())
            .await
            .unwrap();
        let err = server
            .apply_archive(work, step)
            .await
            .expect_err("no longer mine");
        assert_eq!(err.code(), "archive-not-owned");
        assert!(!work.node(&card.id).await.unwrap().archived);
    }

    #[tokio::test]
    async fn project_owned_edit_is_standalone_and_every_card_read_shows_system() {
        let dir = tempfile::tempdir().unwrap();
        let plain = board_server(&dir).await;
        orch_card(&plain, "terms", "Glossary").await;
        living_agent_of_type(plain.settings_db().unwrap(), "napier", "aaaaaa", "orch").await;
        let claim = hylla_settings::claim_board_name(dir.path(), "napier").unwrap();
        let orch = plain.clone().with_board_channel(
            crate::board_channel::BoardChannel::new(
                std::time::Duration::from_secs(1),
                Author::new("napier").unwrap(),
                None,
            )
            .holding(claim),
        );
        let get = || {
            plain.run_card_get(CardGetParams {
                card_id: "terms".into(),
                ..Default::default()
            })
        };
        let version = get().await.unwrap().version;
        let input = serde_json::json!({"card_key":"terms", "author":"napier", "version":version, "make_project_owned":true});
        let parse = |value| serde_json::from_value::<CardEditParams>(value).expect("adoption edit");
        for field in ["title", "body", "links", "editors", "to"] {
            let mut mixed = input.clone();
            mixed[field] = if matches!(field, "title" | "body") {
                serde_json::json!("No")
            } else {
                serde_json::json!([])
            };
            let err = orch.run_card_edit(parse(mixed)).await.expect_err("mixed");
            assert!(err.to_string().contains("make_project_owned"), "{err}");
        }
        plain
            .run_card_edit(parse(input.clone()))
            .await
            .expect_err("typed orch");
        assert_eq!(get().await.unwrap().version, version);
        orch.run_card_edit(parse(input.clone()))
            .await
            .expect("held orch");
        assert_eq!(
            orch.run_card_edit(parse(input)).await.unwrap_err().code(),
            "drift"
        );
        assert_eq!(get().await.unwrap().author, "system");
        for params in [
            BoardGetParams::default(),
            BoardGetParams {
                limit: Some(1),
                columns: Some(vec!["backlog".into()]),
                ..Default::default()
            },
            BoardGetParams {
                card_ids: Some(vec!["terms".into()]),
                ..Default::default()
            },
        ] {
            let read = plain.run_board_get(params).await.unwrap();
            assert_eq!(
                read.cards
                    .iter()
                    .find(|c| c.card_id == "terms")
                    .unwrap()
                    .author,
                "system"
            );
        }
        let work = plain.work_graph().unwrap();
        let id = work.card_id_named("terms");
        let writers = card_writers(work, &id).await.unwrap();
        assert!(!writers.iter().any(|w| w == "orchestrator" || w == "system"));
    }

    #[tokio::test]
    async fn card_edit_and_patch_need_the_orchs_own_live_claim() {
        let dir = tempfile::tempdir().expect("tempdir");
        let plain = board_server(&dir).await;
        orch_card(&plain, "note", "Note").await;
        living_agent_of_type(
            plain.settings_db().expect("settings"),
            "napier",
            "aaaaaa",
            "orch",
        )
        .await;
        let channel = |name: &str| {
            let claim = hylla_settings::claim_board_name(dir.path(), name).expect("hold");
            plain.clone().with_board_channel(
                crate::board_channel::BoardChannel::new(
                    std::time::Duration::from_secs(1),
                    Author::new(name).expect("writer"),
                    None,
                )
                .holding(claim),
            )
        };
        let orch = channel("napier");
        let other = channel("scribe");
        let edit = || CardEditParams {
            card_key: "note".into(),
            author: "napier".into(),
            version: None,
            title: Some("Edited".into()),
            body: None,
            links: None,
            to: None,
            editors: None,
            make_project_owned: false,
        };
        let read = || {
            plain.run_card_get(CardGetParams {
                card_id: "note".into(),
                ..Default::default()
            })
        };
        let patch = |version| CardPatchParams {
            card_key: "note".into(),
            author: "napier".into(),
            version,
            title: Some("Patched".into()),
            ops: vec![],
            links_add: vec![],
            links_remove: vec![],
        };
        let before = read().await.expect("before").version;
        for caller in [&other, &plain] {
            let err = caller.run_card_edit(edit()).await.expect_err("not held");
            assert_eq!(err.code(), "not-the-author", "{err}");
            let err = caller
                .run_card_patch(patch(before.clone()))
                .await
                .expect_err("not held");
            assert_eq!(err.code(), "not-the-author", "{err}");
        }
        assert_eq!(read().await.expect("unchanged").version, before);
        orch.run_card_edit(edit()).await.expect("held edit");
        orch.run_card_patch(patch(read().await.expect("edited").version))
            .await
            .expect("held patch");
    }

    /// The author names an editor through `editors`, which a card read shows;
    /// that editor then changes the card's words through the same tool, and
    /// another agent is still refused. An editor naming more is refused with
    /// its own code, and `editors` goes on its own.
    #[tokio::test]
    async fn the_author_names_an_editor_through_the_edit_tool() {
        let dir = tempfile::tempdir().expect("tempdir");
        let orch = board_server(&dir).await;
        orch_card(&orch, "almanac-x", "Almanac x").await;
        let edit = |author: &str, title: Option<&str>, editors: Option<&[&str]>| CardEditParams {
            card_key: "almanac-x".into(),
            author: author.into(),
            version: None,
            title: title.map(Into::into),
            body: None,
            links: None,
            to: None,
            editors: editors.map(|e| e.iter().map(|n| (*n).to_owned()).collect()),
            make_project_owned: false,
        };
        // With each other field in turn, editors are refused: each change
        // has its own line.
        let with = |set: &dyn Fn(&mut CardEditParams)| {
            let mut params = edit("orchestrator", None, Some(&["librarian"]));
            set(&mut params);
            params
        };
        for (what, params) in [
            ("title", with(&|p| p.title = Some("Both".into()))),
            ("body", with(&|p| p.body = Some("Both".into()))),
            ("links", with(&|p| p.links = Some(Vec::new()))),
            ("to", with(&|p| p.to = Some(vec!["planner".into()]))),
        ] {
            let mixed = orch
                .run_card_edit(params)
                .await
                .expect_err("editors on their own");
            assert_eq!(mixed.code(), "recipient-invalid", "{what}: {mixed}");
        }
        orch.run_card_edit(edit("orchestrator", None, Some(&["librarian"])))
            .await
            .expect("the author names its editor");
        let card = orch
            .run_card_get(CardGetParams {
                card_id: "almanac-x".into(),
                ..Default::default()
            })
            .await
            .expect("read");
        assert_eq!(card.editors, ["librarian"]);
        orch.run_card_edit(edit("librarian", Some("By the librarian"), None))
            .await
            .expect("the named editor edits");
        let refused = orch
            .run_card_edit(edit("builder", Some("Taken over"), None))
            .await
            .expect_err("named nowhere");
        assert_eq!(refused.code(), "not-the-author", "{refused}");
        let more = orch
            .run_card_edit(edit("librarian", None, Some(&["librarian", "builder"])))
            .await
            .expect_err("an editor names no more");
        assert_eq!(more.code(), "editors-refused", "{more}");
    }

    /// The orchestrator changes a column only with the person's yes to that
    /// exact change, once per answer; a pinned agent never does.
    #[tokio::test]
    async fn a_column_change_takes_the_persons_yes_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        let orch = board_server(&dir).await;
        orch_card(&orch, "x", "Board tidy").await;
        let asked = orch
            .run_question_ask(QuestionAskParams {
                card_id: "x".into(),
                author: "orchestrator".into(),
                title: "May I hide the column backlog?".into(),
                body: "It has been empty for a week.".into(),
                refs: Vec::new(),
                work_refs: Vec::new(),
                attachments: Vec::new(),
                to: Vec::new(),
                links: Vec::new(),
            })
            .await
            .expect("ask");
        let work = orch.work_graph().expect("work");
        let question = work
            .node(&super::super::search::parse_node_id(asked.node_id.clone()))
            .await
            .expect("question");
        let change = |approved_by: String| BoardColumnChangeParams {
            change: ColumnChangeWire::Hide {
                name: "backlog".into(),
            },
            approved_by,
            author: "orchestrator".into(),
        };
        let hidden = || async {
            orch.run_board_columns()
                .await
                .expect("columns")
                .columns
                .into_iter()
                .find(|c| c.name == "backlog")
                .expect("backlog")
                .hidden
        };

        let err = orch
            .run_board_column_change(change(asked.node_id.clone()))
            .await
            .expect_err("a question is no yes");
        assert_eq!(err.code(), "not-approved", "{err}");
        assert!(!hidden().await);

        // The person answers in the app.
        let yes = work
            .answer(
                &question,
                Author::new(hylla_work::DEVELOPER).expect("author"),
                "yes",
            )
            .await
            .expect("answer");
        let after = orch
            .run_board_column_change(change(yes.id.to_string()))
            .await
            .expect("approved");
        assert!(
            after
                .columns
                .iter()
                .any(|c| c.name == "backlog" && c.hidden)
        );
        assert!(hidden().await);
        let err = orch
            .run_board_column_change(change(yes.id.to_string()))
            .await
            .expect_err("used once");
        assert_eq!(err.code(), "approval-used", "{err}");

        let agent = server(Some(work_graph_reopen(&dir).await), Some(pin())).await;
        let err = agent
            .run_board_column_change(change(yes.id.to_string()))
            .await
            .expect_err("orchestrator only");
        assert_eq!(err.code(), BOARD_WRITE_FORBIDDEN, "{err}");
        assert!(
            HyllaServer::combined_tool_router()
                .list_all()
                .iter()
                .any(|t| t.name.as_ref() == "hylla_board_column_change"),
            "the tool is served"
        );
    }

    /// An agent must not read, in an answered automatic question's words, card
    /// text the person wrote while the card was in the person's own column:
    /// the words the person sent are the current ones, and
    /// the reply for the card must be the one an id that never existed gets.
    #[tokio::test]
    async fn card_get_after_an_answer_names_no_text_written_while_the_card_was_private() {
        let dir = tempfile::tempdir().unwrap();
        let orch = board_server(&dir).await;
        orch_card(&orch, "qwords-private", "Original choice").await;
        let work = work_graph_reopen(&dir).await;
        let id = work.id_for(WorkNodeKind::Card, "qwords-private").unwrap();
        let card = work.node(&id).await.unwrap();
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).unwrap());
        let limits = WorkLimits::resolve(&cascade).unwrap();
        let question = work
            .ask_about_card(&card, Author::new("orchestrator").unwrap(), &limits, None)
            .await
            .unwrap();
        let settings = {
            let db = hylla_settings::SettingsDb::open_in_memory()
                .await
                .expect("settings");
            db.seed_default_board_delivery().await.expect("delivery");
            db
        };
        hylla_work::board_columns(&settings).await.expect("columns");
        let board = hylla_work::Board::new(&work, &settings);
        let private_card = board
            .place(&card, &Author::new("orchestrator").unwrap(), "drafts", None)
            .await
            .expect("moved into Drafts");
        assert_eq!(private_card.column.as_deref(), Some("drafts"));
        assert_ne!(private_card.uuid, card.uuid);
        assert!(
            hylla_work::board_columns(&settings)
                .await
                .expect("columns")
                .private()
                .contains("drafts")
        );
        let edited_in_private = {
            let board = hylla_work::Board::new(&work, &settings);
            board
                .edit(
                    &private_card,
                    &Author::new("orchestrator").unwrap(),
                    Some("Drafts-only title".into()),
                    Some("Drafts-only words".into()),
                    &limits,
                )
                .await
                .expect("edited while private")
        };
        work.answer(&question, Author::new("reviewer").unwrap(), "yes")
            .await
            .expect("answer");
        let replaced = {
            let board = hylla_work::Board::new(&work, &settings);
            board
                .edit(
                    &edited_in_private,
                    &Author::new("orchestrator").unwrap(),
                    Some("Sent title".into()),
                    Some("Sent words".into()),
                    &limits,
                )
                .await
                .expect("replaced while private")
        };
        let board = hylla_work::Board::new(&work, &settings);
        let replaced = board
            .set_recipients(
                &replaced,
                &Author::new("orchestrator").unwrap(),
                vec!["reviewer".to_owned()],
            )
            .await
            .expect("addressed before sending");
        let _sent = board
            .place(
                &replaced,
                &Author::new("orchestrator").unwrap(),
                "backlog",
                None,
            )
            .await
            .expect("moved back out");

        // The person's path (fe-api work_board.rs) keeps the answer-time words;
        // its test lives beside that route, per the checker's plan.

        let read = orch
            .run_card_get(CardGetParams {
                card_id: "qwords-private".into(),
                include_threads: Some(true),
                ..Default::default()
            })
            .await
            .expect("read");
        let titles: Vec<Option<&str>> = read.questions.iter().map(|q| q.title.as_deref()).collect();
        let bodies: Vec<&str> = read.questions.iter().map(|q| q.body.as_str()).collect();
        assert!(
            titles.iter().all(|t| *t != Some("Drafts-only title")),
            "pre-answer title written while the card was private reached an agent: {titles:?}"
        );
        assert!(
            bodies.iter().all(|b| !b.contains("Drafts-only words")),
            "pre-answer text written while the card was private reached an agent: {bodies:?}"
        );
        let entry = orch
            .run_board_entry_get(BoardEntryGetParams {
                entry_id: question.id.to_string(),
            })
            .await
            .expect("entry read");
        let entry_json = serde_json::to_value(&entry).expect("entry json");
        let entry_text = entry_json.to_string();
        assert!(
            !entry_text.contains("Drafts-only"),
            "pre-answer words written while the card was private reached an agent through the \
             entry read: {entry_text}"
        );
    }

    /// An agent must not read, in an answered automatic question's words, card
    /// text the person wrote while the card was in the person's own column,
    /// even though the version the answer found was written by
    /// a later write that changed no text — a pin here. The write that produced
    /// that version carries no text mark, so the mark that decides is the one
    /// the text's own private write left.
    #[tokio::test]
    async fn card_get_after_an_answer_names_no_text_from_a_private_edit_a_later_text_free_write_carries()
     {
        let dir = tempfile::tempdir().unwrap();
        let orch = board_server(&dir).await;
        orch_card(&orch, "qwords-pin", "Original choice").await;
        // A neighbour in the column, so the card has a place to change.
        orch_card(&orch, "qwords-pin-neighbour", "Neighbour").await;
        let work = work_graph_reopen(&dir).await;
        let id = work.id_for(WorkNodeKind::Card, "qwords-pin").unwrap();
        let card = work.node(&id).await.unwrap();
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).unwrap());
        let limits = WorkLimits::resolve(&cascade).unwrap();
        let question = work
            .ask_about_card(&card, Author::new("orchestrator").unwrap(), &limits, None)
            .await
            .unwrap();
        let settings = {
            let db = hylla_settings::SettingsDb::open_in_memory()
                .await
                .expect("settings");
            db.seed_default_board_delivery().await.expect("delivery");
            db
        };
        hylla_work::board_columns(&settings).await.expect("columns");
        let board = hylla_work::Board::new(&work, &settings);
        let private_card = board
            .place(&card, &Author::new("orchestrator").unwrap(), "drafts", None)
            .await
            .expect("moved into Drafts");
        assert_eq!(private_card.column.as_deref(), Some("drafts"));
        assert_ne!(private_card.uuid, card.uuid);
        let neighbour = work
            .node(
                &work
                    .id_for(WorkNodeKind::Card, "qwords-pin-neighbour")
                    .unwrap(),
            )
            .await
            .unwrap();
        board
            .place(
                &neighbour,
                &Author::new("orchestrator").unwrap(),
                "drafts",
                None,
            )
            .await
            .expect("a neighbour in Drafts");
        // Metadata writes must not replace the authority of the text write.
        let edited_in_private = {
            let board = hylla_work::Board::new(&work, &settings);
            board
                .edit(
                    &private_card,
                    &Author::new("orchestrator").unwrap(),
                    None,
                    Some("Drafts-only words".into()),
                    &limits,
                )
                .await
                .expect("edited while private")
        };
        let pinned = {
            let board = hylla_work::Board::new(&work, &settings);
            board
                .pin(
                    &edited_in_private,
                    &Author::new("orchestrator").unwrap(),
                    true,
                )
                .await
                .expect("pinned while private")
        };
        // Two more writes that touch no text: who it goes to, and its place.
        let readdressed = board
            .set_recipients(
                &pinned,
                &Author::new("orchestrator").unwrap(),
                vec!["reviewer".to_owned()],
            )
            .await
            .expect("readdressed while private");
        let mut pinned = readdressed.clone();
        let mut reordered = false;
        for position in [1, 0] {
            let moved = board
                .place_outcome(
                    &pinned,
                    &Author::new("orchestrator").unwrap(),
                    "drafts",
                    Some(position),
                )
                .await
                .expect("reordered while private");
            pinned = moved.card;
            reordered |= moved.changed;
            if reordered {
                break;
            }
        }
        assert!(reordered, "the card must change place in its column");
        // The historical column must be public so only the text's write mark can hide it.
        let public = board
            .place(
                &pinned,
                &Author::new("orchestrator").unwrap(),
                "backlog",
                None,
            )
            .await
            .expect("send private-era text before answering");
        assert_ne!(public.uuid, edited_in_private.uuid);
        assert_eq!(public.body, "Drafts-only words");
        let answer = work
            .answer(&question, Author::new("reviewer").unwrap(), "yes")
            .await
            .expect("answer");
        let answer_version = work.node_version(&answer.id).await.expect("stored answer");
        let before = Snapshot::new(answer_version.window.snapshot_start.value() - 1);
        let history = work.history(&card.id).await.expect("stored card versions");
        let edited_version = history
            .iter()
            .find(|version| version.node.uuid == edited_in_private.uuid)
            .expect("stored text edit");
        let answer_time = history
            .iter()
            .find(|version| {
                version.window.snapshot_start <= before
                    && version.window.snapshot_end.is_none_or(|end| before < end)
            })
            .expect("card version at answer minus one");
        assert!(
            answer_time.window.snapshot_start > edited_version.window.snapshot_start,
            "the answer must read a later producer than the text edit"
        );
        assert_eq!(answer_time.node.title, edited_version.node.title);
        assert_eq!(answer_time.node.body, edited_version.node.body);
        let historical = work.card_at(&card.id, before).await.unwrap().unwrap();
        assert_eq!(historical.node.uuid, answer_time.node.uuid);
        assert_eq!(historical.column.as_deref(), Some("backlog"));
        let pinned = board
            .place(
                &public,
                &Author::new("orchestrator").unwrap(),
                "drafts",
                None,
            )
            .await
            .expect("private again before replacement");
        let replaced = {
            let board = hylla_work::Board::new(&work, &settings);
            board
                .edit(
                    &pinned,
                    &Author::new("orchestrator").unwrap(),
                    Some("Sent title".into()),
                    Some("Sent words".into()),
                    &limits,
                )
                .await
                .expect("replaced while private")
        };
        let board = hylla_work::Board::new(&work, &settings);
        let replaced = board
            .set_recipients(
                &replaced,
                &Author::new("orchestrator").unwrap(),
                vec!["reviewer".to_owned()],
            )
            .await
            .expect("addressed before sending");
        let _sent = board
            .place(
                &replaced,
                &Author::new("orchestrator").unwrap(),
                "backlog",
                None,
            )
            .await
            .expect("moved back out");

        let read = orch
            .run_card_get(CardGetParams {
                card_id: "qwords-pin".into(),
                include_threads: Some(true),
                ..Default::default()
            })
            .await
            .expect("read");
        let shown = read
            .questions
            .iter()
            .find(|q| q.node_id == question.id.as_str())
            .expect("the answered question is shown");
        assert_eq!(shown.title.as_deref(), Some("Sent title"));
        assert_eq!(shown.body, "Sent words");
        let entry = orch
            .run_board_entry_get(BoardEntryGetParams {
                entry_id: question.id.to_string(),
            })
            .await
            .expect("question entry");
        assert_eq!(entry.entry.entry.body, "Sent words");
        let titles: Vec<Option<&str>> = read.questions.iter().map(|q| q.title.as_deref()).collect();
        let bodies: Vec<&str> = read.questions.iter().map(|q| q.body.as_str()).collect();
        assert!(
            titles.iter().all(|t| *t != Some("Original choice")),
            "the answered question must not show the answer-time title: {titles:?}"
        );
        assert!(
            bodies.iter().all(|b| !b.contains("Drafts-only words")),
            "pre-answer text written while the card was private reached an agent: {bodies:?}"
        );
    }

    /// A private ask and answer must not revive replaced words on any agent route.
    #[tokio::test]
    async fn private_ask_and_answer_hide_replaced_words_on_card_entry_and_channel() {
        const SECRET: &str = "PrivateAnswerCanary731";
        let dir = tempfile::tempdir().unwrap();
        let orch = board_server(&dir).await;
        orch_card(&orch, "private-answered-all-routes", "Initial public title").await;
        let work = work_graph_reopen(&dir).await;
        let settings = orch.settings_db().unwrap();
        settings
            .require_board_delivery()
            .await
            .expect("declared delivery");
        let board = hylla_work::Board::new(&work, settings);
        let author = Author::new("orchestrator").unwrap();
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).unwrap());
        let limits = WorkLimits::resolve(&cascade).unwrap();
        let id = work
            .id_for(WorkNodeKind::Card, "private-answered-all-routes")
            .unwrap();
        let card = work.node(&id).await.unwrap();
        let private = board.place(&card, &author, "drafts", None).await.unwrap();
        assert_eq!(private.column.as_deref(), Some("drafts"));
        let private = board
            .set_recipients(&private, &author, vec!["orchestrator".into()])
            .await
            .unwrap();
        let private = board
            .edit(
                &private,
                &author,
                Some(SECRET.into()),
                Some(SECRET.into()),
                &limits,
            )
            .await
            .unwrap();
        let question = work
            .ask_about_card(&private, author.clone(), &limits, None)
            .await
            .unwrap();
        let answer = work
            .answer_addressed(
                &question,
                Author::new("reviewer").unwrap(),
                "yes",
                vec!["orchestrator".into()],
            )
            .await
            .unwrap();

        // The person can still read the private answer-time words.
        let head = work.head().await.unwrap();
        let person_words = head
            .card_question_words(&hylla_work::Sight::person(), &question, &id)
            .await
            .unwrap();
        assert_eq!(person_words.0.as_deref(), Some(SECRET));
        assert_eq!(person_words.1, SECRET);

        let safe = board
            .edit(
                &private,
                &author,
                Some("Safe sent title".into()),
                Some("Safe sent body".into()),
                &limits,
            )
            .await
            .unwrap();
        let sent = board.place(&safe, &author, "backlog", None).await.unwrap();
        assert_eq!(sent.column.as_deref(), Some("backlog"));
        let read = orch
            .run_card_get(CardGetParams {
                card_id: "private-answered-all-routes".into(),
                include_threads: Some(true),
                ..Default::default()
            })
            .await
            .unwrap();
        let shown = read
            .questions
            .iter()
            .find(|q| q.node_id == question.id.as_str())
            .unwrap();
        assert_eq!(shown.title.as_deref(), Some("Safe sent title"));
        assert_eq!(shown.body, "Safe sent body");
        assert!(!serde_json::to_string(&read).unwrap().contains(SECRET));
        let entry = orch
            .run_board_entry_get(BoardEntryGetParams {
                entry_id: question.id.to_string(),
            })
            .await
            .unwrap();
        assert_eq!(entry.entry.title.as_deref(), Some("Safe sent title"));
        assert_eq!(entry.entry.entry.body, "Safe sent body");
        assert!(!serde_json::to_string(&entry).unwrap().contains(SECRET));

        let channel = crate::board_channel::BoardChannel::new(
            std::time::Duration::from_millis(1),
            author,
            None,
        );
        let mut watcher = crate::board_channel::Watcher::start(
            channel,
            std::sync::Arc::new(work_graph_reopen(&dir).await),
            Some(settings.clone()),
        );
        let events = watcher.poll().await.expect("declared channel poll");
        let shown = events
            .iter()
            .find(|event| event.item == answer.id)
            .expect("the addressed answer reaches the channel");
        assert!(shown.content.contains("Safe sent title"), "{shown:?}");
        assert!(shown.content.contains("Safe sent body"), "{shown:?}");
        assert!(!format!("{events:?}").contains(SECRET));
    }

    /// A question's words the board read prepared and could not read on stored
    /// damage fail the agent's whole reply, sealed as fixed words: no card of
    /// the reply reads on beside it, and the reply names neither the row nor
    /// what is wrong with it.
    #[tokio::test]
    async fn a_damaged_question_read_fails_the_whole_board_reply_sealed() {
        let dir = tempfile::tempdir().unwrap();
        let orch = board_server(&dir).await;
        orch_card(&orch, "qread-damaged", "Damaged").await;
        orch_card(&orch, "qread-healthy", "Healthy").await;
        let work = work_graph_reopen(&dir).await;
        let damaged = work
            .id_for(WorkNodeKind::Card, "qread-damaged")
            .expect("damaged card");
        let healthy = work
            .id_for(WorkNodeKind::Card, "qread-healthy")
            .expect("healthy card");
        // One question naming two causes: stored damage the words read meets.
        let question = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Question,
                    key: "two-causes".into(),
                    author: Author::new("orchestrator").unwrap(),
                    body: "Independent words".into(),
                    to: Vec::new(),
                },
                &[
                    (WorkEdgeKind::On, damaged.clone()),
                    (WorkEdgeKind::CausedBy, damaged),
                    (WorkEdgeKind::CausedBy, healthy),
                ],
            )
            .await
            .expect("question");

        let read = orch
            .run_board_get(BoardGetParams {
                limit: None,
                include_archived: false,
                columns: None,
                card_ids: None,
                changed_since: None,
                include_threads: Some(true),
                ..Default::default()
            })
            .await;
        match read {
            Err(error @ CardToolError::ReadCannotComplete { .. }) => {
                let said = error.to_string();
                assert!(
                    !said.contains(question.id.as_str()) && !said.contains("cause"),
                    "the sealed reply names the row or its damage: {said}"
                );
            }
            other => panic!("the whole reply must fail sealed: {other:?}"),
        }
    }
}
