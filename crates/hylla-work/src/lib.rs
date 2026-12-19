//! The WORK graph: runs, cards, comments, questions, answers and outcomes as
//! nodes and edges in their own `work.db`.
//!
//! Same storage port and adapter as the corpus, different FILE: a corpus
//! query cannot return a work node because the corpus connection never sees
//! this file. That is the whole separation; there is no filter to forget.

mod address;
mod agents_running;
mod archive_purge;
mod assignment;
mod attachment;
mod board;
pub mod board_embed;
mod board_graph;
mod card_duties;
mod card_graph;
mod declared;
mod draft;
mod embed;
mod ended_holder;
mod head;
mod lean_writes;
/// The change record's codec: a backward line patch from a new text to its old one.
pub mod line_patch;
mod link;
mod names_offered;
/// A new file saved into a project's own folder for attaching.
pub mod new_file;
mod notice;
mod queue;
pub mod queue_holder;
pub mod queue_holes;
mod queue_rows;
mod receipt_reads;
mod receipt_write;
mod search;
/// Settings changes an agent asks for, decided by the person.
pub mod settings_request;
mod sight;
mod terminal_authority;
mod unbounded_text;
mod user_read;
pub mod write_counter;

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;
use std::sync::Arc;

pub use address::{
    AddressError, Addressed, NOT_ALIVE_REASON, NOT_HELD_NOTE, NOT_READ_NOTE, SKIPPED_NOTE,
    SendTerms, address_message, board_locks, names_held, reply_to_asker, send_locks,
};
pub use agents_running::{
    AGENTS_UNREAD_NOTE, AgentHolding, AgentRunning, AgentsDetail, AgentsRunning,
    AgentsRunningError, NOBODY_RUNNING, PINNED_NOT_LISTED, RowHeld, agents_running,
};
pub use archive_purge::{
    ArchivePurgeKept, ArchivePurgePlan, ArchivePurgePolicy, ArchivePurgePolicyError,
    ArchivePurgeResult, AttachmentCleanup, AttachmentCleanupError, AttachmentCleanupResult,
};
pub use assignment::{Assignment, AssignmentError, AssignmentRecord, AssignmentSet, HolderEnded};
pub use attachment::{AttachPolicy, AttachmentFile, plain_size, probe_all};
pub use board::{
    Board, BoardColumns, BoardControlError, BoardDeletion, CardPatch, ColumnChange, MoveOutcome,
    OpenLink, RecipientsSet, board_columns, board_order, board_settled, check_entry_label,
    taken_off,
};
pub use board_graph::{BOARD_GRAPH_MAX_CARDS, BOARD_GRAPH_MAX_TIES, BoardGraph, BoardGraphBounds};
pub use card_duties::{CardDuties, CardDuty};
pub use card_graph::{
    CardEdge, CardEdgeKind, CardGraph, CardGraphBounds, CardGraphLeftOut, GraphCard, WaitsOnFocus,
};
pub use declared::{
    BoardSearchAnswer, BoardSearchCall, BoardSearchRefusal, BoardSearchRequest, IndexFailCause,
    board_search_setting, check_board_search, declare_board_search, declare_board_search_unready,
    offered_modes, ready_board_search, ready_declared_board_search, search_board_as_declared,
    search_board_timed, search_board_withholding,
};
pub use draft::{
    Draft, DraftError, DraftLines, DraftLink, DraftLinkTarget, DraftRecord, DraftTarget, DraftText,
    DraftVersion, draft_version,
};
pub use embed::{BoardEmbedder, BoardVectors};
pub use ended_holder::{
    EndedCard, EndedHolder, EndedMarks, EndedReceivers, NoNotice, ended_notice, ended_receivers,
};
pub use head::{
    BoardHead, BoardOrder, CardAt, CardBoard, CardBoardRead, CardPlace, CursorAdvance, CursorWake,
    FullReadReason, RecipientCursor, SavedOrders, WorkHead, added_order,
};
pub use link::{
    Changed, FilePlace, ItemLinks, LINK_KEY_MAX_CHARS, LineRange, Link, LinkError, LinkPin,
    LinkTarget, NewLink, NewLinkTarget, PinnedFile, PinnedRead, RevisionReason, UnknownReason,
    carries_links, changes_since, check_link_keys, check_link_text, line_count, links_kept_by_key,
    mention_id, people_on, person_ids_on, pin_file, pin_file_reusing, plain_words, probe_link,
};
pub use names_offered::{NamesOffered, names_offered, names_offered_by};
pub use notice::{NewNotice, Notice, NoticeKind, NoticeRecord, NoticeSource};
pub use queue::{
    NextWork, QueueEvent, QueueEventSource, QueueOffer, QueueRules, QueueWait, sees_blocker,
};
pub use queue_holes::{
    ActualSignal, HiddenRow, HiddenRowKind, HolderStatus, HoleEvidence, HoleSource, HoleState,
    LastCardPlacement, MissingObservation, Observed, QueueHole, QueueHoles, QueueHolesError,
    UnknownEvidence, UnreceivedItem,
};
pub use queue_rows::{QueueCursor, QueueRow, QueueRows};
pub use receipt_write::ReceiptWrite;
pub use search::{
    BoardQuery, BoardSearch, BoardSearchPage, BoardSearchReport, CardHit, CardKind, CardState,
    EntriesFound, EntryAsk, EntryPage, EntryPageError, EntryShown, EntryWords, MatchCount,
    MatchField, MatchReason, MatchVia, MixedWeights, SearchMode, SearchRows, SearchStep,
    SearchSteps,
};
pub use settings_request::{AskedChange, SettingsApproval, SettingsCall};
pub use sight::{Place, Reader, Sight, SightHead, Subject};
pub use terminal_authority::{TerminalAuthority, terminal_authority};
pub use user_read::{ReadDevice, UserReadAction, UserReadRecord, UserReadState};

use camino::Utf8Path;
use futures::TryStreamExt;
use hylla_config::{Cascade, ConfigError, DataDirs};
use hylla_model::{
    ApplyReport, ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, EdgeQuery, ModelError,
    Node, NodeCore, NodeId, NodeIdBuilder, NodeQuery, Scope, Snapshot, SnapshotPredicate,
    SnapshotWindow,
};
pub use hylla_storage::BoardFormat;
use hylla_storage::traits::{InitializeContentExpected, VeracityAnchor};
use hylla_storage::{
    CasDriftCause, CasExpectation, CasIntent, RetireAnchor, Storage, StorageError,
};
pub use hylla_storage_sqlite::RetrySnapshot;
use hylla_storage_sqlite::{SqliteStorage, StoreRole, WriteContention};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Artifact every work node lives under; the file, not this id, is what keeps
/// work nodes out of the corpus.
const WORK_ARTIFACT_ID: &str = "hylla.work";
const WORK_BRANCH: &str = "main";
/// Key of the board's one nesting node ([`WorkNodeKind::Nesting`]).
const NESTING_KEY: &str = "board";

/// Kind of a work-graph node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WorkNodeKind {
    /// One execution of a workflow.
    Run,
    /// A unit of work on the board.
    Card,
    /// Free-form remark on a card.
    Comment,
    /// A question raised on a card.
    Question,
    /// The answer to a question.
    Answer,
    /// The recorded result of a card.
    Outcome,
    /// A line of development a card's work happens on.
    Branch,
    /// A reference to a file on this machine, never a copy of it.
    Attachment,
    /// One recipient's word that one item reached it, or that it read it.
    Receipt,
    /// One device's user-read action, separate from agent delivery receipts.
    UserRead,
    /// The order the person put one column's cards in ("Your order").
    Order,
    /// One board column's own node: every card written into the column
    /// lands with it, and a removal marks it first, so a card arriving and
    /// the column going cannot both succeed.
    Column,
    /// One notice in the person's bell, kept until they clear it or open
    /// what it points to.
    Notice,
    /// The board's one node every change of which card holds which lands
    /// with, so two such changes that would together put a card under
    /// itself cannot both succeed.
    Nesting,
    /// A durable file-cleanup journal, never a user board item.
    AttachmentCleanup,
    /// The person's unsent comment on one card, or answer to one question,
    /// kept so every device the person uses opens it. No edge ties it to the
    /// card, so no thread, board or search read meets it.
    Draft,
    /// Who owes and who does one duty on a card, and its place in the queue.
    /// A [`WorkEdgeKind::DutyOf`] edge links it to its card in the graph. Every
    /// read of a card's thread, order and last change picks its edges by kind
    /// and leaves that one out, and a write of the duty revises only the duty's
    /// row, so writing it disturbs nothing of the card. A card's duties are
    /// found by their id, which starts with the card's; a read of several
    /// cards' duties at a pin finds them by the edge.
    Assignment,
    /// One event that handed work over: what happened, recorded so a handover's
    /// line can name it. It hangs on nothing, so it holds nothing open.
    // A second event system beside workflow events; card refactor-one-core-after-dogfood-2026-11-05.
    QueueEvent,
}

impl WorkNodeKind {
    const ALL: [Self; 18] = [
        Self::Run,
        Self::Card,
        Self::Comment,
        Self::Question,
        Self::Answer,
        Self::Outcome,
        Self::Branch,
        Self::Attachment,
        Self::Receipt,
        Self::UserRead,
        Self::Order,
        Self::Column,
        Self::Notice,
        Self::Nesting,
        Self::AttachmentCleanup,
        Self::Draft,
        Self::Assignment,
        Self::QueueEvent,
    ];

    /// Whether a node of this kind is something written for someone to read,
    /// so it may name who it is for and take receipts.
    #[must_use]
    pub fn is_item(self) -> bool {
        matches!(
            self,
            Self::Card | Self::Comment | Self::Question | Self::Answer
        )
    }

    /// Whether a node of this kind is an entry in a card's thread, so it may
    /// carry a label.
    #[must_use]
    pub fn is_entry(self) -> bool {
        matches!(
            self,
            Self::Comment | Self::Question | Self::Answer | Self::Outcome
        )
    }

    /// Storage `kind` token.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Run => "work.run",
            Self::Card => "work.card",
            Self::Comment => "work.comment",
            Self::Question => "work.question",
            Self::Answer => "work.answer",
            Self::Outcome => "work.outcome",
            Self::Branch => "work.branch",
            Self::Attachment => "work.attachment",
            Self::Receipt => "work.receipt",
            Self::UserRead => "work.user_read",
            Self::Order => "work.order",
            Self::Column => "work.column",
            Self::Notice => "work.notice",
            Self::Nesting => "work.nesting",
            Self::AttachmentCleanup => "work.attachment_cleanup",
            Self::Draft => "work.draft",
            Self::Assignment => "work.assignment",
            Self::QueueEvent => "work.queue_event",
        }
    }

    /// Whether a node of this kind may name who it is for: an item, and the
    /// person's draft of one, which keeps whom they picked.
    fn takes_recipients(self) -> bool {
        self.is_item() || self == Self::Draft
    }

    /// Id path segment; distinct per kind so equal keys of different kinds
    /// never share an id.
    fn segment(self) -> &'static str {
        &self.as_str()["work.".len()..]
    }

    fn from_token(token: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == token)
    }

    /// The kind of the node `id` names, read from the id itself: every work
    /// id is built as `<artifact>@<branch>/<kind>/<key>` ([`WorkGraph::id_for`]),
    /// so a link can say what it names when the node is not to hand. `None`
    /// for an id not built that way.
    #[must_use]
    pub fn of_id(id: &NodeId) -> Option<Self> {
        let rest = id
            .as_str()
            .strip_prefix(WORK_ARTIFACT_ID)?
            .strip_prefix('@')?
            .strip_prefix(WORK_BRANCH)?
            .strip_prefix('/')?;
        let (segment, key) = rest.split_once('/')?;
        if key.is_empty() || key.contains('/') {
            return None;
        }
        Self::ALL.into_iter().find(|k| k.segment() == segment)
    }
}

/// Kind of a work-graph edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WorkEdgeKind {
    /// card -> run.
    StepOf,
    /// comment | question | outcome -> card.
    On,
    /// answer -> question.
    Answers,
    /// any -> any.
    CausedBy,
    /// card -> branch.
    OnBranch,
    /// any -> any: context a writer pointed at, never a dependency.
    RefersTo,
    /// card -> card: the card this one's work belongs to.
    ChildOf,
    /// attachment -> card | comment | question | answer | outcome.
    AttachedTo,
    /// receipt -> card | comment | question | answer.
    ReceiptOf,
    /// user read -> card | comment | question | answer | notice.
    ReadOf,
    /// attachment -> attachment: a marked copy to the file it was made from,
    /// both on one card.
    CopyOf,
    /// assignment -> card: the card a duty is on. A duty's first write opens
    /// it, and the card's delete or purge closes it with the card. It adds no
    /// thread line, no move and no card version, since those reads pick edges
    /// by kind. An older build that skips edge kinds it does not know refuses
    /// to delete a card that has a duty, and its purge keeps such a card; both
    /// damage nothing. A build older than that skip reads a duty's edges as
    /// corrupt. A rare edge, card
    /// edge-an-older-build-meets-a-duty-edge-it-does-not-know-2026-11-17.
    DutyOf,
}

impl WorkEdgeKind {
    const ALL: [Self; 12] = [
        Self::StepOf,
        Self::On,
        Self::Answers,
        Self::CausedBy,
        Self::OnBranch,
        Self::RefersTo,
        Self::ChildOf,
        Self::AttachedTo,
        Self::ReceiptOf,
        Self::ReadOf,
        Self::CopyOf,
        Self::DutyOf,
    ];

    /// Storage `relation_kind` token.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::StepOf => "step_of",
            Self::On => "on",
            Self::Answers => "answers",
            Self::CausedBy => "caused_by",
            Self::OnBranch => "on_branch",
            Self::RefersTo => "refers_to",
            Self::ChildOf => "child_of",
            Self::AttachedTo => "attached_to",
            Self::ReceiptOf => "receipt_of",
            Self::ReadOf => "read_of",
            Self::CopyOf => "copy_of",
            Self::DutyOf => "duty_of",
        }
    }

    fn from_token(token: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == token)
    }

    /// Whether `from -[self]-> to` is a legal endpoint pairing.
    fn admits(self, from: WorkNodeKind, to: WorkNodeKind) -> bool {
        use WorkNodeKind as K;
        match self {
            Self::StepOf => from == K::Card && to == K::Run,
            Self::On => matches!(from, K::Comment | K::Question | K::Outcome) && to == K::Card,
            Self::Answers => from == K::Answer && to == K::Question,
            Self::CausedBy | Self::RefersTo => !matches!(to, K::UserRead | K::Receipt),
            Self::OnBranch => from == K::Card && to == K::Branch,
            Self::ChildOf => from == K::Card && to == K::Card,
            Self::AttachedTo => {
                from == K::Attachment
                    && matches!(
                        to,
                        K::Card | K::Comment | K::Question | K::Answer | K::Outcome
                    )
            }
            Self::ReceiptOf => from == K::Receipt && to.is_item(),
            Self::ReadOf => from == K::UserRead && (to.is_item() || to == K::Notice),
            Self::CopyOf => from == K::Attachment && to == K::Attachment,
            Self::DutyOf => from == K::Assignment && to == K::Card,
        }
    }
}

/// Edges whose source belongs to the node it points at: a card delete takes
/// them along with each thread item rather than being held open by them.
const SATELLITE_EDGES: [WorkEdgeKind; 3] = [
    WorkEdgeKind::AttachedTo,
    WorkEdgeKind::ReceiptOf,
    WorkEdgeKind::ReadOf,
];

/// Who wrote a node: the name they had then, never blank, and the id that
/// name meant then, so history stays true after the name moves to a new id.
/// A node written before ids were kept has none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Author {
    name: String,
    id: Option<String>,
}

impl Author {
    /// # Errors
    /// [`WorkError::EmptyAuthor`] on a blank name.
    pub fn new(name: impl Into<String>) -> Result<Self, WorkError> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(WorkError::EmptyAuthor);
        }
        Ok(Self { name, id: None })
    }

    /// The same writer, known by `id`.
    #[must_use]
    pub fn with_id(self, id: impl Into<String>) -> Self {
        Self {
            id: Some(id.into()),
            ..self
        }
    }

    /// The id the name meant when this writer wrote; `None` for a node written
    /// before ids were kept, or a writer no id was looked up for.
    #[must_use]
    pub fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    /// A name a caller gives for who writes: an agent's, or the person's on
    /// the CLI. Refused unless every character is one of
    /// [`AUTHOR_NAME_CHARS`], so no name can look like another's.
    /// [`new`](Self::new) stays open for names already stored.
    ///
    /// # Errors
    /// [`WorkError::EmptyAuthor`] on a blank name,
    /// [`WorkError::SystemAuthor`] for the internal writer, or
    /// [`WorkError::AuthorCharset`] naming the first character refused.
    pub fn named(name: impl Into<String>) -> Result<Self, WorkError> {
        let name = name.into();
        if name.is_empty() {
            return Err(WorkError::EmptyAuthor);
        }
        if name == hylla_config::BOARD_SYSTEM {
            return Err(WorkError::SystemAuthor);
        }
        if let Some(bad) = name.chars().find(|c| !author_name_char(*c)) {
            return Err(WorkError::AuthorCharset { name, bad });
        }
        Ok(Self { name, id: None })
    }

    /// The author name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.name
    }

    /// Whether this is Hylla’s internal board writer.
    #[must_use]
    pub fn is_system(&self) -> bool {
        self.name == hylla_config::BOARD_SYSTEM
    }

    /// Full agreement applies to agent writers, not card makers. The board
    /// handles the person's text-only edit by comparing old and new references.
    /// Look up aliases only on a mismatch; this never creates an identity.
    ///
    /// # Errors
    /// The mismatch for an agent, or a failure reading board aliases.
    pub async fn enforce_link_text(
        &self,
        settings: Option<&hylla_settings::SettingsDb>,
        result: Result<(), LinkError>,
    ) -> Result<(), WorkError> {
        let Err(error) = result else { return Ok(()) };
        if self.is_developer() {
            return Ok(());
        }
        if let Some(settings) = settings {
            let aliases = settings
                .board_aliases()
                .await
                .map_err(|source| WorkError::AuthorId {
                    name: self.name.clone(),
                    source: Box::new(source),
                })?;
            let names = hylla_settings::BoardNames::new(aliases, Vec::new());
            if names.current(self.as_str()) == names.current(DEVELOPER) {
                return Ok(());
            }
        }
        Err(error.into())
    }

    /// Whether this is the person the board notifies, who never needs telling
    /// about what he wrote himself.
    #[must_use]
    pub fn is_developer(&self) -> bool {
        self.name == DEVELOPER
    }
}

/// The author the desktop and the phone write as: the person the board
/// notifies.
pub const DEVELOPER: &str = hylla_config::BOARD_PERSON;

/// The characters a caller-given author name may hold, in words.
pub const AUTHOR_NAME_CHARS: &str = "lowercase ASCII letters, digits, '-', '_' and '.'";

/// Whether `c` is one of [`AUTHOR_NAME_CHARS`].
fn author_name_char(c: char) -> bool {
    hylla_config::is_board_name_char(c)
}

/// The words around a change another writer made first, in a
/// [`WorkError::Drift`]'s `what`; [`drift_change`] takes them off again.
const DRIFT_BY: &str = "another writer ";
const DRIFT_FIRST: &str = " first";
/// The change [`what_changed`] names when it can say nothing more exact.
const DRIFT_UNNAMED: &str = "changed it";

/// `change`, said as another writer's that landed first.
fn by_another(change: &str) -> String {
    format!("{DRIFT_BY}{change}{DRIFT_FIRST}")
}

/// The change alone, as "moved it to ready", from a [`WorkError::Drift`]'s
/// `what`, for a refusal said to the person, who reads no "writer"; `None`
/// when `what` names no exact change another writer made.
#[must_use]
pub fn drift_change(what: &str) -> Option<&str> {
    what.strip_prefix(DRIFT_BY)?
        .strip_suffix(DRIFT_FIRST)
        .filter(|change| *change != DRIFT_UNNAMED)
}

/// What another writer changed between `read` and `now`, in words, for a
/// refusal; `None` is a node gone since it was read.
fn what_changed(read: &WorkNode, now: Option<&WorkNode>) -> String {
    let Some(now) = now else {
        return by_another("deleted it");
    };
    if read.kind == WorkNodeKind::Order {
        return by_another(&format!("reordered the column {}", now.body));
    }
    if read.kind == WorkNodeKind::Nesting {
        return by_another("changed which card holds which");
    }
    if read.kind == WorkNodeKind::Column {
        return if now.removing.is_some() {
            format!("the column {} is being removed", now.body)
        } else {
            by_another(&format!("put a card in the column {}", now.body))
        };
    }
    let mut said: Vec<String> = Vec::new();
    if read.column != now.column {
        said.push(match &now.column {
            Some(column) => format!("moved it to {column}"),
            None => "moved it".to_owned(),
        });
    }
    if read.archived != now.archived {
        said.push(
            if now.archived {
                "archived it"
            } else {
                "restored it"
            }
            .to_owned(),
        );
    }
    if read.pinned != now.pinned {
        said.push(
            if now.pinned {
                "pinned it"
            } else {
                "unpinned it"
            }
            .to_owned(),
        );
    }
    if read.card_kind != now.card_kind || read.colour != now.colour {
        said.push("changed its kind or colour".to_owned());
    }
    if read.title != now.title || read.body != now.body {
        said.push("edited its text".to_owned());
    }
    if read.order != now.order {
        said.push("reordered it".to_owned());
    }
    if read.kind == WorkNodeKind::Card && read.to != now.to {
        said.push("changed who it goes to".to_owned());
    }
    if read.project_owned != now.project_owned || read.editors != now.editors {
        said.push("changed who may edit it".to_owned());
    }
    if said.is_empty() {
        by_another(DRIFT_UNNAMED)
    } else {
        by_another(&said.join(" and "))
    }
}

/// What a card's delete closes, read before its write.
struct RetirePlan {
    doomed: Vec<NodeId>,
    rows: Vec<Node>,
    anchors: BTreeMap<NodeId, RetireAnchor>,
    edges: Vec<Edge>,
    absent: BTreeSet<NodeId>,
    assignments: Vec<NodeId>,
}

/// The refusal of a write anchored on `card`'s thread as it was read, which
/// another writer added to or took from since.
fn thread_changed(card: &WorkNode) -> WorkError {
    WorkError::Drift {
        id: card.id.clone(),
        expected: card.uuid,
        what: thread_changed_what(),
    }
}

/// What [`thread_changed`] says changed, for a route that reads
/// [`WorkError::ThreadNotAsRead`] alike: a person never typed the thread they
/// were shown, so a wrong one reads to them as one that changed.
#[must_use]
pub fn thread_changed_what() -> String {
    by_another("added to or removed from its thread")
}

/// What a refused delete says points at the node. A delete must not break a link
/// the reader cannot see, so the refusal stands with nothing it may name. Named
/// limit: an agent can so learn that something unseen refers to the node, as a
/// node nothing refers to would have gone. With any referrer it may see, the
/// words are the same whether or not a hidden one sits beside it.
fn pointed_at_by(by: &[NodeId]) -> String {
    if by.is_empty() {
        "something the caller cannot see".to_owned()
    } else {
        format!("{by:?}")
    }
}

impl WorkError {
    /// Another writer held `work.db`'s lock past the declared wait: nothing
    /// is wrong with the write, and a later try may land.
    #[must_use]
    pub fn is_lock_contention(&self) -> bool {
        match self {
            Self::Storage(StorageError::Backend(source)) => matches!(
                source.downcast_ref::<hylla_storage_sqlite::SqliteError>(),
                Some(hylla_storage_sqlite::SqliteError::WriteContention { .. })
            ),
            _ => false,
        }
    }

    /// A failure about one row of board data, whichever layer found it: a row
    /// in `work.db` or `settings.db` that cannot be read, a record on its way
    /// into one, or an id with no row where it was looked up. Such an error
    /// holds the row's id or text, which can belong to a card its reader has no
    /// access to. A missing row is usually damage and can be a delete that
    /// landed first; this does not tell them apart. A storage refusal no read
    /// cures, [`Self::is_raw_cas_fault`], is one too. A lock, a driver failure or
    /// any other refused write is not one: a caller can act on those.
    #[must_use]
    pub fn is_row_failure(&self) -> bool {
        match self {
            Self::Corrupt { .. }
            | Self::Storage(
                StorageError::WorkNodeCorrupt { .. } | StorageError::NodeNotFound { .. },
            ) => true,
            Self::Storage(StorageError::CasDrift { .. }) => self.is_raw_cas_fault(),
            Self::Storage(StorageError::Backend(source)) => matches!(
                source.downcast_ref::<hylla_storage_sqlite::SqliteError>(),
                Some(
                    hylla_storage_sqlite::SqliteError::CorruptRow(_)
                        | hylla_storage_sqlite::SqliteError::Json(_)
                )
            ),
            Self::SettingsDecision(source) | Self::SettingsRead(source) => {
                matches!(**source, hylla_settings::SettingsError::CorruptRow(_))
            }
            Self::AuthorId { source, .. } => {
                matches!(&**source, hylla_settings::SettingsError::CorruptRow(_))
            }
            Self::DecidedBoardBehind { source, .. } => source.is_row_failure(),
            Self::QuestionRead { source, .. } => source.is_row_failure(),
            _ => false,
        }
    }

    /// The fault in `work.db`'s file itself this error reports, if it is one.
    #[must_use]
    pub fn store_fault(&self) -> Option<hylla_storage_sqlite::StoreFault> {
        match self {
            Self::Storage(StorageError::Backend(source)) => source
                .downcast_ref::<hylla_storage_sqlite::SqliteError>()
                .and_then(hylla_storage_sqlite::SqliteError::store_fault),
            _ => None,
        }
    }

    /// A storage refusal of a guarded write that no layer here named as a
    /// [`Self::Drift`]: a write out of retries, a target closed under it, or a
    /// fault in stored history. An agent's reply never holds its text, so that
    /// edge logs this error.
    #[must_use]
    pub fn is_raw_cas_refusal(&self) -> bool {
        matches!(self, Self::Storage(StorageError::CasDrift { .. }))
    }

    /// A raw storage refusal that is a lost race, which a fresh read may cure.
    /// This is the one place that names such a cause. A cause it does not name is
    /// a fault, so a new one never tells an agent that another writer got there
    /// first.
    #[must_use]
    pub fn is_raw_cas_race(&self) -> bool {
        matches!(
            self,
            Self::Storage(StorageError::CasDrift {
                cause: CasDriftCause::AnchorDrift
                    | CasDriftCause::TargetAbsent
                    | CasDriftCause::StaleSnapshot,
                ..
            })
        )
    }

    /// A raw storage refusal no read cures: broken stored history, a request
    /// that breaks its contract, or the working band.
    #[must_use]
    pub fn is_raw_cas_fault(&self) -> bool {
        self.is_raw_cas_refusal() && !self.is_raw_cas_race()
    }

    /// The refusal of a write anchored on `read` that found `now` there
    /// instead, or nothing.
    #[must_use]
    pub fn drift(read: &WorkNode, now: Option<&WorkNode>) -> Self {
        Self::Drift {
            id: read.id.clone(),
            expected: read.uuid,
            what: what_changed(read, now),
        }
    }
}

/// Input for [`WorkGraph::create`].
#[derive(Debug, Clone)]
pub struct NewWorkNode {
    /// Node kind.
    pub kind: WorkNodeKind,
    /// Caller-stable key; with `kind` it forms the deterministic id.
    pub key: String,
    /// Who wrote it.
    pub author: Author,
    /// Free text.
    pub body: String,
    /// Who it is for, by name; empty for no one. Only a card, comment,
    /// question or answer takes names.
    pub to: Vec<String>,
}

/// A work node as read back.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkNode {
    /// Deterministic path id.
    pub id: NodeId,
    /// Uuid of this version of the node.
    pub uuid: Uuid,
    /// Node kind.
    pub kind: WorkNodeKind,
    /// Who wrote it.
    pub author: Author,
    /// Free text.
    pub body: String,
    /// A board card's or a question's title; `None` on every other kind.
    pub title: Option<String>,
    /// A card's board column, one the caller's registry declared.
    pub column: Option<String>,
    /// The branch a card's work happens on.
    pub branch: Option<String>,
    /// Corpus nodes the writer pointed at. They live in another file, so they
    /// ride the payload; refs to work nodes are `refers_to` edges instead.
    pub refs: Vec<CorpusRef>,
    /// A board card hidden from the default board read. Its versions and
    /// everything hanging on it stay stored and readable.
    pub archived: bool,
    /// The file an attachment node refers to; `None` on every other kind.
    pub attachment: Option<AttachmentFile>,
    /// A comment sent as an escalation, which puts its card back on top of
    /// the board. `false` on every other kind.
    pub escalated: bool,
    /// Who the item is for, by name; empty on every other kind and on an item
    /// written before recipients were kept, which is never sent.
    pub to: Vec<String>,
    /// When the item was written, RFC 3339 in UTC. `work.db` keeps no clock
    /// time of its own; `None` on every other kind and on an item written
    /// before the time was kept.
    pub sent_at: Option<String>,
    /// What a receipt node records; `None` on every other kind.
    pub receipt: Option<ReceiptRecord>,
    /// The person's device action; never an agent delivery receipt.
    pub user_read: Option<UserReadRecord>,
    /// A board card the person pinned, which stays on top of its column in
    /// every sort. `false` on every other kind.
    pub pinned: bool,
    /// A board card's declared kind; `None` for none and on every other kind.
    pub card_kind: Option<String>,
    /// A board card's colour, one the board offers; `None` for none and on
    /// every other kind.
    pub colour: Option<String>,
    /// A thread entry's declared label; `None` for none and on every other
    /// kind.
    pub label: Option<String>,
    /// Whether a thread entry notifies whoever `to` names; `None` on an entry
    /// written before entries said so, and on every other kind.
    pub notify: Option<bool>,
    /// The board change a thread line records; `None` on every other entry
    /// and kind.
    pub change: Option<BoardChange>,
    /// The cards of one column in the order the person put them, on an order
    /// node; `None` on every other kind.
    pub order: Option<Vec<NodeId>>,
    /// On a column node, the declaration a removal is taking away, by its
    /// row id in `settings.db`: no card is written into the column while it
    /// is declared by that row. `None` on every other kind and while no
    /// removal is under way.
    pub removing: Option<String>,
    /// The desktop terminal a question was asked from, as the app named it
    /// there (`hylla_config::TERMINAL_IDENTITY_VAR`), so the app can tell
    /// that terminal's wait is already covered by this question's push.
    /// `None` on every other kind and on a question asked outside one.
    pub terminal: Option<String>,
    /// What a bell notice says and points to; `None` on every other kind.
    pub notice: Option<NoticeRecord>,
    /// On a question, the settings change an agent asks the person to
    /// approve; on its answer, their decision. `None` on every other node.
    pub settings_approval: Option<SettingsApproval>,
    /// What the item's text links to, by key; empty on every kind that is
    /// not a card or a thread entry.
    pub links: Vec<Link>,
    /// Who besides a board card's author may change its title and text, by
    /// current name, as its author named them; empty on every other kind.
    pub editors: Vec<String>,
    /// The project owns this card. An older core rewriting it drops the mark,
    /// so the card falls back to its first author.
    pub project_owned: bool,
    /// What a draft node is for and its picked links; `None` on every other
    /// kind.
    pub draft: Option<DraftRecord>,
    /// Who owes and does an assignment's duty, and its queue place; `None` on
    /// every other kind.
    pub assignment: Option<AssignmentRecord>,
    /// What happened, on a queue event node; `None` on every other kind.
    pub queue_event: Option<QueueEvent>,
    /// On the answer to a question a card raised about itself, the words that
    /// question showed when the answer landed; `None` on every other node and
    /// on an answer written before they were kept.
    pub(crate) question_words: Option<AnsweredWords>,
}

/// What an automatic question showed when its answer landed, kept on the
/// answer so a later read of the question needs no history of its card: the
/// card's question words then, the column the card stood in, and whether
/// those words were last put there while that column was the person's alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AnsweredWords {
    pub(crate) title: String,
    pub(crate) body: String,
    pub(crate) column: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) private: bool,
}

impl WorkNode {
    /// The maker for current rights and display, not the writer of this version.
    #[must_use]
    pub fn effective_maker(&self, first: &Author) -> Author {
        if self.project_owned {
            Author {
                name: hylla_config::BOARD_SYSTEM.to_owned(),
                id: None,
            }
        } else {
            first.clone()
        }
    }

    /// Only body or link edits must repair legacy mismatches.
    fn check_changed_text(&self, body: &str, links: &[Link]) -> Result<(), LinkError> {
        if carries_links(self.kind) && (body != self.body || links != self.links) {
            check_link_text(
                self.title
                    .as_deref()
                    .filter(|_| self.kind == WorkNodeKind::Question),
                body,
                links.iter().map(|l| l.key.as_str()),
            )?;
        }
        Ok(())
    }

    /// A new node of `kind` carrying nothing but its text: every field a kind
    /// may add starts empty.
    fn fresh(id: NodeId, kind: WorkNodeKind, author: Author, body: String) -> Self {
        Self {
            id,
            uuid: Uuid::new_v4(),
            kind,
            author,
            body,
            title: None,
            column: None,
            branch: None,
            refs: Vec::new(),
            archived: false,
            attachment: None,
            escalated: false,
            to: Vec::new(),
            sent_at: None,
            receipt: None,
            user_read: None,
            pinned: false,
            card_kind: None,
            colour: None,
            label: None,
            notify: None,
            change: None,
            order: None,
            removing: None,
            terminal: None,
            notice: None,
            settings_approval: None,
            links: Vec::new(),
            editors: Vec::new(),
            project_owned: false,
            draft: None,
            assignment: None,
            queue_event: None,
            question_words: None,
        }
    }

    /// Whether this entry is a line the board wrote to record a change to its
    /// card (a move, pin, style, archive, edit, re-parent or recipients
    /// change), not words anyone wrote in the thread. An agent reads such a
    /// line in the card's history, never in its thread or its search.
    #[must_use]
    pub fn is_board_change(&self) -> bool {
        self.kind == WorkNodeKind::Comment && self.change.is_some()
    }

    /// What this entry says to the one reading it now. A re-parent line names
    /// each parent by `name`, asked at read time: the reader's surface knows
    /// whether that reader may see the parent, and its title then
    /// ([`WorkHead::line_name`]). Every other entry says its stored text.
    ///
    /// # Errors
    /// Whatever `name` returns.
    pub fn words<E>(&self, name: impl FnMut(&NodeId) -> Result<String, E>) -> Result<String, E> {
        self.change
            .as_ref()
            .and_then(|c| c.reparent_words(name))
            .unwrap_or_else(|| Ok(self.body.clone()))
    }

    /// The fields of this line's recorded change that an agent's read leaves
    /// out, as they name a column or a place from while the card was the
    /// person's alone. Empty for any other line. A line that entered such a
    /// column marks itself by its stored flag, since its words name its two ends
    /// and so cannot equal one fixed string.
    #[must_use]
    pub fn private_place_fields(&self) -> &'static [&'static str] {
        let in_the_words = self.body == PRIVATE_MOVE_WORDS;
        let settled_there = self.body.starts_with(PRIVATE_SETTLE_WORDS);
        match &self.change {
            Some(BoardChange::Moved { .. }) if in_the_words => &["from", "to", "position"],
            Some(BoardChange::Reordered { .. }) if in_the_words => &["column", "position"],
            Some(BoardChange::Moved { .. }) if settled_there => &["from"],
            Some(BoardChange::Moved { revealed: true, .. }) => &["from"],
            Some(BoardChange::Moved {
                concealed: true,
                position: Some(_),
                ..
            }) => &["position"],
            _ => &[],
        }
    }
}

/// What a [`BoardChange::Moved`] or [`BoardChange::Reordered`] line says while
/// both of its ends are the person's alone, and the only mark such a line
/// carries. Where a card went before it was sent stays the person's after it is
/// sent. The line sending it says only where it went now.
///
/// The words are the stored text, so every reader gets them, the person too.
/// The change keeps its columns and place for the person's own routes, and an
/// agent's read leaves them out by [`WorkNode::private_place_fields`]. A stored
/// field would stop an older serve reading the line, since [`BoardChange`]
/// refuses unknown fields. A line already stored keeps these words, so
/// rewording them shows its places.
///
/// Named limits: these words are stored bodies, so the person's thread shows them
/// too, and the app renders no `from`, `to`, `column` or `position`, so on screen
/// the person cannot read where their card went inside their own columns. A line
/// stored before these words keeps the column names and place in its text and its
/// change, as no read can tell which columns were private then; only what such a
/// line records itself is left out, a sending line's `from` and a going-in line's
/// `position`, whose words still say the place. An old serve shows these
/// fields to agents until it restarts. The line a card leaves a public column on
/// keeps its two ends, as agents are told that move when it happens; its place
/// inside the person's column stays out of its words and out of an agent's read,
/// and `hidden` then says a place was set, never which.
pub const PRIVATE_MOVE_WORDS: &str = "Moved while private.";

/// How the line starts when a settings decision moves a card out of a column
/// that is the person's alone, and the only mark such a line carries. The rest
/// says what was decided and where the card went, which agents may read, so the
/// line cannot equal one fixed string; the column it left stays stored for the
/// person and an agent's read leaves it out. Lines a decision moves from a public
/// column never start this way. A line already stored keeps these words, so
/// rewording them shows its column.
pub const PRIVATE_SETTLE_WORDS: &str = "Decided while private.";

/// The words of a [`BoardChange::Recipients`] line written while the card's
/// column was the person's alone, and the only mark such a line carries. Its
/// names stay stored, because what a card took off is read back from them, and
/// an agent's read and search leave them out of a line in these words. A stored
/// field would stop an older serve reading the line, since [`BoardChange`]
/// refuses unknown fields.
///
/// A line already stored keeps these words, so rewording them shows its names.
///
/// Named limits: an old serve shows these names to agents until it restarts.
/// The channel's notice to a reader such a line added tells them only that
/// they were added, and by whom. A line naming a reader as added also turns
/// that reader's `hylla_board_pending` `total` to null when it is left unread
/// at the limit: this tells them only about their own name, and other rows
/// give the same null. Search leaves the line's names out of its hits, but
/// bm25 reads the whole index, so the score on a visible row holding one of
/// those words moves with the hidden rows holding it, this one among them.
pub const PRIVATE_RECIPIENTS_WORDS: &str = "Changed who it goes to.";

/// The words of a title-only edit line written while the card's column was the
/// person's alone, and the mark that names the write. The public words of the
/// same edit quote the old and new title, which an agent must not read from
/// before the card was sent. A line already stored keeps these words, so
/// rewording them shows the title it hid.
pub const PRIVATE_TITLE_WORDS: &str = "Edited the title.";

/// The words of an edit line that changed both title and text while the card's
/// column was the person's alone, and the mark that names the write. A line
/// already stored keeps these words, so rewording them shows the text it hid.
pub const PRIVATE_TITLE_AND_TEXT_WORDS: &str = "Edited the title and the text.";

/// The words of a text-only edit line written while the card's column was the
/// person's alone, and the mark that names the write. The public words of the
/// same edit name nothing hidden, but the two must not share one string: the
/// words are the only mark a read has, and a shared one would leave a private
/// text edit unreadable as such.
///
/// Named limit: a text-only line stored while the two strings were shared
/// carries the public words, so no read can tell it from a public edit and its
/// text can still reach an agent through an answered question's words.
pub const PRIVATE_TEXT_WORDS: &str = "Edited the text while private.";

/// One board change, as the thread line that records it carries it. Column
/// names are the ids cards store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum BoardChange {
    /// The card went to another column.
    Moved {
        /// The column it left.
        from: String,
        /// The column it entered.
        to: String,
        /// Where in that column it was put; `None` when no place was asked,
        /// so it arrived on top.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        position: Option<usize>,
        /// It left a column whose cards are the person's alone, so this sends
        /// the whole card.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        revealed: bool,
        /// It entered such a column, so this line alone is sent.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        concealed: bool,
    },
    /// The card was put in another place in its own column.
    Reordered {
        /// Its column.
        column: String,
        /// Its new place, counted from the top.
        position: usize,
    },
    /// The card was pinned to the top of its column.
    Pinned,
    /// The card was unpinned.
    Unpinned,
    /// The card was archived.
    Archived,
    /// The card was restored from the archive.
    Restored,
    /// The card's title or text was changed; the earlier text stays in its
    /// history.
    Edited {
        /// The title changed.
        title: bool,
        /// The text changed.
        body: bool,
    },
    /// The card's kind or colour was changed.
    Styled {
        /// Its kind now; `None` for none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<String>,
        /// Its colour now; `None` for none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        colour: Option<String>,
    },
    /// The card was put under another card, or taken out from under one.
    /// Only its parent link changed: its id, text, thread, column and
    /// sub-cards stay as they were.
    Reparented {
        /// The card it was under; `None` for none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<NodeId>,
        /// The card it is under now; `None` for none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<NodeId>,
    },
    /// The card's own recipients were changed after it was made.
    Recipients {
        /// Each name it now goes to that it did not, by current name.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        added: Vec<String>,
        /// Each name it no longer goes to, by current name.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        removed: Vec<String>,
    },
    /// The card's author changed who besides them may edit its title and
    /// text.
    Editors {
        /// Each name that may edit it now and could not, by current name.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        added: Vec<String>,
        /// Each name that may no longer edit it, by current name.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        removed: Vec<String>,
    },
}

impl BoardChange {
    /// The stored word for the change, as a wire `action`.
    #[must_use]
    pub fn action(&self) -> &'static str {
        match self {
            Self::Moved { .. } => "moved",
            Self::Reordered { .. } => "reordered",
            Self::Pinned => "pinned",
            Self::Unpinned => "unpinned",
            Self::Archived => "archived",
            Self::Restored => "restored",
            Self::Edited { .. } => "edited",
            Self::Styled { .. } => "styled",
            Self::Reparented { .. } => "reparented",
            Self::Recipients { .. } => "recipients",
            Self::Editors { .. } => "editors",
        }
    }

    /// What a re-parent line says, naming each parent by `name`; `None` for
    /// any other change, whose line says its stored text.
    fn reparent_words<E>(
        &self,
        mut name: impl FnMut(&NodeId) -> Result<String, E>,
    ) -> Option<Result<String, E>> {
        let Self::Reparented { from, to } = self else {
            return None;
        };
        let mut said = || -> Result<String, E> {
            Ok(match (from, to) {
                (None, Some(to)) => format!("Put under {}.", name(to)?),
                (Some(was), None) => format!("Taken out from under {}.", name(was)?),
                (Some(was), Some(to)) => {
                    let was = name(was)?;
                    format!("Moved from under {was} to under {}.", name(to)?)
                }
                (None, None) => "Its parent did not change.".to_owned(),
            })
        };
        Some(said())
    }
}

/// How a re-parent line names, to its reader, a parent that reader may not
/// see.
pub const PRIVATE_CARD: &str = "a private card";
/// How a re-parent line names a parent that is no longer on the board.
pub const REMOVED_CARD: &str = "a card no longer on the board";
/// How a re-parent line's stored text names each parent: by no title and no
/// id, since which name a parent may go by depends on who reads the line and
/// when.
const UNNAMED_CARD: &str = "a card";

/// A card's title as a thread line quotes it.
#[must_use]
pub fn quoted(title: &str) -> String {
    format!("“{title}”")
}

/// What a thread entry says about itself beyond its text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EntryMeta {
    /// A declared label; checked against the declaration by the caller.
    pub label: Option<String>,
    /// Whether it notifies whoever it names.
    pub notify: Option<bool>,
}

/// The thread line one board change writes beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeLine {
    /// Who made the change.
    pub author: Author,
    /// The line as a person reads it.
    pub body: String,
    /// The change, for a reader that acts on it.
    pub change: BoardChange,
    /// Who it is sent to; empty sends it to no one.
    pub to: Vec<String>,
}

/// One column's new order in a board write, with the order node it was made
/// from as the writer read it; `None` when the column had none.
#[derive(Debug, Clone, PartialEq)]
pub struct OrderWrite {
    /// The column.
    pub column: String,
    /// Its order node as read; the write is refused as drift if it moved.
    pub read: Option<WorkNode>,
    /// Its cards, top first.
    pub cards: Vec<NodeId>,
}

/// What one board write changes on the card itself; every field left `None`
/// stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CardChange {
    /// A new column, which must be declared.
    pub column: Option<String>,
    /// Pinned or not.
    pub pinned: Option<bool>,
    /// Archived or not.
    pub archived: Option<bool>,
    /// A new title, one plain line.
    pub title: Option<String>,
    /// New text.
    pub body: Option<String>,
    /// A new kind, or `Some(None)` for none.
    pub card_kind: Option<Option<String>>,
    /// A new colour, or `Some(None)` for none.
    pub colour: Option<Option<String>>,
    /// Who the card itself goes to now, by current name.
    pub to: Option<Vec<String>>,
    /// Who besides its author may edit the card now, by current name.
    pub editors: Option<Vec<String>>,
}

impl CardChange {
    /// Whether it changes nothing on the card.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    fn apply(self, card: &mut WorkNode) {
        if let Some(column) = self.column {
            card.column = Some(column);
        }
        if let Some(pinned) = self.pinned {
            card.pinned = pinned;
        }
        if let Some(archived) = self.archived {
            card.archived = archived;
        }
        if let Some(title) = self.title {
            card.title = Some(title);
        }
        if let Some(body) = self.body {
            card.body = body;
        }
        if let Some(kind) = self.card_kind {
            card.card_kind = kind;
        }
        if let Some(colour) = self.colour {
            card.colour = colour;
        }
        if let Some(to) = self.to {
            card.to = to;
        }
        if let Some(editors) = self.editors {
            card.editors = editors;
        }
    }
}

/// How far one item has got with one recipient.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReceiptStage {
    /// Handed to the recipient's session; it may not have read it.
    Delivered,
    /// The recipient said it read it.
    Received,
    /// A push about it reached the recipient's phone through the declared
    /// sink. A push that was turned off, refused or never sent writes none,
    /// so this is the one proof the person was told.
    Pushed,
}

impl ReceiptStage {
    /// The word stored and shown for the stage.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Delivered => "delivered",
            Self::Received => "received",
            Self::Pushed => "pushed",
        }
    }
}

/// What a receipt node records. The item it is about is its `receipt_of`
/// edge, and its author is the recipient.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptRecord {
    /// The recipient.
    pub to: String,
    /// How far the item got.
    pub stage: ReceiptStage,
    /// When, RFC 3339 in UTC.
    pub at: String,
}

/// One receipt, with the item it is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Receipt {
    /// The receipt node.
    pub id: NodeId,
    /// The item it is about.
    pub item: NodeId,
    /// The recipient.
    pub to: String,
    /// How far the item got.
    pub stage: ReceiptStage,
    /// When, RFC 3339 in UTC.
    pub at: String,
}

/// A pointer from a work node to one corpus node.
///
/// `work.db` and the corpus are separate files, so no edge can cross; the ref
/// is a typed address instead. It is checked for shape only: the corpus it
/// names may be closed, re-ingested or on another machine, and the address
/// stays meaningful regardless.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CorpusRef {
    artifact_id: String,
    branch: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    path_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    uuid: Option<Uuid>,
}

/// What a [`CorpusRef`] addresses inside its artifact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CorpusTarget {
    /// The path id shared by every version of the node.
    PathId(String),
    /// The uuid of one version of the node.
    Uuid(Uuid),
}

impl CorpusRef {
    /// # Errors
    /// [`WorkError::InvalidRef`] naming what is wrong.
    pub fn new(
        artifact_id: impl Into<String>,
        branch: impl Into<String>,
        target: CorpusTarget,
    ) -> Result<Self, WorkError> {
        let (path_id, uuid) = match target {
            CorpusTarget::PathId(p) => (Some(p), None),
            CorpusTarget::Uuid(u) => (None, Some(u)),
        };
        let made = Self {
            artifact_id: artifact_id.into(),
            branch: branch.into(),
            path_id,
            uuid,
        };
        made.validate()?;
        Ok(made)
    }

    /// Artifact the node lives in.
    #[must_use]
    pub fn artifact_id(&self) -> &str {
        &self.artifact_id
    }

    /// Branch the node lives on.
    #[must_use]
    pub fn branch(&self) -> &str {
        &self.branch
    }

    /// The addressed node.
    #[must_use]
    pub fn target(&self) -> CorpusTarget {
        match (&self.path_id, self.uuid) {
            (Some(p), _) => CorpusTarget::PathId(p.clone()),
            (None, Some(u)) => CorpusTarget::Uuid(u),
            // `validate` admits exactly one of the two.
            (None, None) => unreachable!("validated CorpusRef carries a target"),
        }
    }

    fn validate(&self) -> Result<(), WorkError> {
        let bad = |reason: String| Err(WorkError::InvalidRef { reason });
        let artifact = match ArtifactRef::new(self.artifact_id.clone(), self.branch.clone()) {
            Ok(a) => a,
            Err(e) => return bad(e.to_string()),
        };
        if self.artifact_id == WORK_ARTIFACT_ID {
            return bad("a work node is a work ref, not a corpus ref".to_owned());
        }
        for (field, value) in [("artifact_id", &self.artifact_id), ("branch", &self.branch)] {
            if value.trim() != value {
                return bad(format!(
                    "{field} {value:?} has leading or trailing whitespace"
                ));
            }
        }
        match (&self.path_id, self.uuid) {
            (Some(_), Some(_)) => bad("give path_id or uuid, not both".to_owned()),
            (None, None) => bad("give path_id or uuid".to_owned()),
            (None, Some(u)) if u.is_nil() => bad("uuid must not be nil".to_owned()),
            (None, Some(_)) => Ok(()),
            (Some(path), None) => {
                // A path id is rooted at `<artifact_id>@<branch>`; any other
                // root names a node outside the artifact the ref claims.
                let root = artifact.to_string();
                let Some(rest) = path.strip_prefix(&root).and_then(|r| r.strip_prefix('/')) else {
                    return bad(format!("path_id {path:?} is not a node under {root:?}"));
                };
                // Every segment must name something: an empty one (`//`, a
                // trailing `/`) or a `..` step would let two strings address
                // one node, or a node outside the root.
                if let Some(seg) = rest.split('/').find(|s| s.is_empty() || *s == "..") {
                    return bad(format!(
                        "path_id {path:?} has an {} segment",
                        if seg.is_empty() { "empty" } else { "`..`" }
                    ));
                }
                Ok(())
            }
        }
    }
}

/// Input for [`WorkGraph::ask`] and [`WorkGraph::follow_up`].
#[derive(Debug, Clone)]
pub struct NewQuestion {
    /// Caller-stable key.
    pub key: String,
    /// Who asked.
    pub author: Author,
    /// One line; never blank.
    pub title: String,
    /// The full explanation.
    pub body: String,
    /// Corpus nodes the question points at.
    pub refs: Vec<CorpusRef>,
    /// Who it is for, by name. A follow-up given no one goes to whoever
    /// asked the question it follows up.
    pub to: Vec<String>,
    /// The desktop terminal the asker runs in, when it runs in one.
    pub terminal: Option<String>,
}

/// Declared size limits, in characters, on what a board write carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkLimits {
    title_max_chars: usize,
    body_max_chars: usize,
    key_max_chars: usize,
}

impl WorkLimits {
    /// The limits `cascade` declares.
    ///
    /// # Errors
    /// [`WorkError::Config`] naming the missing or invalid key.
    pub fn resolve(cascade: &Cascade) -> Result<Self, WorkError> {
        let d = hylla_config::resolve_work_limits(cascade)?;
        Ok(Self {
            title_max_chars: d.title_max_chars.value.get(),
            body_max_chars: d.body_max_chars.value.get(),
            key_max_chars: d.key_max_chars.value.get(),
        })
    }

    fn within(field: &'static str, text: &str, max: usize) -> Result<(), WorkError> {
        let chars = text.chars().count();
        if chars > max {
            return Err(WorkError::TooLong { field, chars, max });
        }
        Ok(())
    }

    /// The most characters a title may hold.
    #[must_use]
    pub fn title_max_chars(&self) -> usize {
        self.title_max_chars
    }

    /// The most characters a body may hold.
    #[must_use]
    pub fn body_max_chars(&self) -> usize {
        self.body_max_chars
    }

    /// Refuses a title that is blank, over the limit, or not one plain line.
    ///
    /// # Errors
    /// [`WorkError::EmptyTitle`], [`WorkError::TooLong`], [`WorkError::BadTitle`].
    pub fn check_title(&self, title: &str) -> Result<(), WorkError> {
        if title.trim().is_empty() {
            return Err(WorkError::EmptyTitle);
        }
        Self::within("title", title, self.title_max_chars)?;
        one_plain_line(title)
    }

    /// Refuses a body that is blank or over the limit.
    ///
    /// # Errors
    /// [`WorkError::EmptyBody`], [`WorkError::TooLong`].
    pub fn check_body(&self, field: &'static str, body: &str) -> Result<(), WorkError> {
        if body.trim().is_empty() {
            return Err(WorkError::EmptyBody { field });
        }
        Self::within(field, body, self.body_max_chars)
    }

    /// Refuses a caller-chosen key over the limit.
    ///
    /// # Errors
    /// [`WorkError::TooLong`].
    pub fn check_key(&self, key: &str) -> Result<(), WorkError> {
        Self::within("key", key, self.key_max_chars)
    }
}

/// A title is shown as one line, so anything that breaks, hides or reorders
/// the line is refused rather than escaped.
fn one_plain_line(title: &str) -> Result<(), WorkError> {
    let bad = |reason| Err(WorkError::BadTitle { reason });
    if title.trim() != title {
        return bad("leading or trailing whitespace");
    }
    for c in title.chars() {
        if c.is_control() {
            return bad("control character");
        }
        if matches!(c, '\u{2028}' | '\u{2029}') {
            return bad("line or paragraph separator");
        }
        if matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}') {
            return bad("bidi control");
        }
    }
    Ok(())
}

/// The board columns a caller's registry declares. Columns are an open
/// registry owned outside this crate, so the caller hands the declared set in
/// and a move to any other name is refused. Each name may carry the id of the
/// declaration it was read from, which tells a column declared again apart
/// from one a removal is taking away.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeclaredColumns(BTreeMap<String, Option<String>>);

impl DeclaredColumns {
    /// # Errors
    /// [`WorkError::EmptyColumn`] on a blank name, [`WorkError::PaddedName`]
    /// on a padded one.
    pub fn new<I, S>(names: I) -> Result<Self, WorkError>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self::with_ids(names.into_iter().map(|name| (name, None)))
    }

    /// The columns `declared` names, each with the id of its declaration.
    ///
    /// # Errors
    /// As [`new`](Self::new).
    pub fn with_ids<I, S>(declared: I) -> Result<Self, WorkError>
    where
        I: IntoIterator<Item = (S, Option<String>)>,
        S: Into<String>,
    {
        let mut map = BTreeMap::new();
        for (name, id) in declared {
            let name = name.into();
            if name.trim().is_empty() {
                return Err(WorkError::EmptyColumn);
            }
            refuse_padded(&name)?;
            map.insert(name, id);
        }
        Ok(Self(map))
    }

    /// Refuses `column` unless it is declared, as a card write would.
    ///
    /// # Errors
    /// [`WorkError::UndeclaredColumn`] naming what is declared.
    pub fn admit(&self, column: &str) -> Result<(), WorkError> {
        if self.0.contains_key(column) {
            Ok(())
        } else {
            Err(WorkError::UndeclaredColumn {
                column: column.to_owned(),
                declared: self.0.keys().cloned().collect(),
            })
        }
    }

    /// The id of the declaration `column` was read from, when the caller
    /// gave one.
    fn declaration(&self, column: &str) -> Option<&str> {
        self.0.get(column).and_then(Option::as_deref)
    }
}

/// A file sent in the same write as the comment it goes with.
#[derive(Debug, Clone)]
pub struct NewAttachment {
    /// The file, probed before the write.
    pub file: AttachmentFile,
    /// The file this one is a marked copy of, if it is one.
    pub copy_of: Option<CopyOf>,
}

/// The file a marked copy was made from: a file already on the card, or one
/// sent beside the copy because it was not on the card yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CopyOf {
    /// An attachment on the card itself or on anything in its thread.
    Attached(NodeId),
    /// An earlier file of the same write, by its place in the list; earlier
    /// only, so no two files can each be the other's copy.
    Earlier(usize),
}

/// Input for [`WorkGraph::create_card`].
#[derive(Debug, Clone)]
pub struct NewCard {
    /// Caller-stable key.
    pub key: String,
    /// Who wrote it.
    pub author: Author,
    /// Short title. Never blank.
    pub title: String,
    /// Starting column; must be declared.
    pub column: String,
    /// Free text.
    pub body: String,
    /// Who it is for, by name; empty for no one.
    pub to: Vec<String>,
}

/// One stored version of a work node and the window it was current for.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkNodeVersion {
    /// The node as that version reads.
    pub node: WorkNode,
    /// When it was current; `snapshot_end == None` is HEAD.
    pub window: SnapshotWindow,
}

/// What [`WorkGraph::delete_card`] closed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardDeletion {
    /// The deleted card.
    pub card: NodeId,
    /// The card and every node of its thread, each closed.
    pub nodes: Vec<NodeId>,
    /// Edge windows closed with them, each duty's edge to the card included.
    pub edges_closed: usize,
    /// The snapshot every window closed at; a read pinned before it still
    /// sees them.
    pub closed_at: Snapshot,
    /// The card's duties the delete did not settle, so it says so: every one when the
    /// queue's step after the delete did not run, else only the rows that step
    /// could not read. A duty is a record of work, so it is never closed with its
    /// card.
    pub assignments_left: Vec<NodeId>,
    /// The card's duties the queue's step after the delete ended, by a new version
    /// in the queue's finished state, in id order. [`crate::Board::delete_card`]
    /// takes that step; [`WorkGraph::delete_card`] alone leaves this empty.
    pub duties_ended: Vec<NodeId>,
}

/// A work edge as read back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkEdge {
    /// Source node.
    pub from: NodeId,
    /// Edge kind.
    pub kind: WorkEdgeKind,
    /// Target node.
    pub to: NodeId,
}

/// What a recorded settings decision did, in the words a person reads.
fn decided_words(approved: bool) -> &'static str {
    if approved {
        "Approved, and the change was applied."
    } else {
        "Denied, so nothing was changed."
    }
}

/// Work-graph failures.
#[derive(Debug, thiserror::Error)]
pub enum WorkError {
    /// The whole-search budget expired before publication was admitted.
    #[error(
        "board search exceeded search_deadline_ms: budget {budget_ms}ms, elapsed {elapsed_ms}ms{timings}"
    )]
    SearchDeadlineExceeded {
        /// Declared whole-search budget.
        budget_ms: u64,
        /// Boxed so the wide elapsed-time integer does not enlarge every work error.
        elapsed_ms: Box<u128>,
        /// Timing-only detail when the caller observed the search steps and reader.
        timings: String,
    },
    /// The declared duration cannot be represented by the host clock.
    #[error("search_deadline_ms budget {budget_ms}ms exceeds the host clock range")]
    SearchDeadlineOutOfRange {
        /// The refused declaration.
        budget_ms: u64,
    },

    /// Recipient selection must be rebuilt at the requested pin.
    #[error(
        "recipient-scoped views cannot refresh; rebuild with recipient_head_at or recipient_head_cached_at"
    )]
    RecipientViewRefreshUnsupported,
    /// A narrow sight view was asked about a subject it was not read for, so it
    /// may lack the rows that decide it.
    #[error("the sight view was not read for {id}; read it for that subject")]
    NotInSightView {
        /// The subject's id.
        id: NodeId,
    },
    /// An author name was blank.
    #[error("work node author must not be empty")]
    EmptyAuthor,
    /// Only the core writes as the system.
    #[error("Only Hylla can write as system. Use your own name instead")]
    SystemAuthor,
    /// A caller-given author name held a character outside
    /// [`AUTHOR_NAME_CHARS`]: a look-alike or invisible one would let a
    /// thread line pass for someone else's.
    #[error(
        "the author name {name:?} holds {bad:?} (U+{code:04X}); an author name holds only {AUTHOR_NAME_CHARS}",
        code = u32::from(*bad)
    )]
    AuthorCharset {
        /// The name as given.
        name: String,
        /// The first character refused.
        bad: char,
    },
    /// The id a writer's name means could not be read or kept in
    /// `settings.db`, so nothing was written without it.
    #[error("could not look up the id of the writer {name:?} in settings.db: {source}")]
    AuthorId {
        /// The writer's name.
        name: String,
        /// Why.
        #[source]
        source: Box<hylla_settings::SettingsError>,
    },
    /// `settings.db` could not say who holds a board name or what names mean,
    /// so nothing was written.
    #[error("could not read the board's names in settings.db; nothing was written: {0}")]
    SettingsRead(#[source] Box<hylla_settings::SettingsError>),
    /// A key was blank, `.` or `..`, or held `/` or a control character, any
    /// of which would forge or hide another id's path.
    #[error(
        "work node key {key:?} must be non-empty, not . or .., with no '/' or control character"
    )]
    InvalidKey {
        /// The rejected key.
        key: String,
    },
    /// A settings request is settled only by the person's Approve or Deny
    /// in the app, never by a written answer.
    #[error(
        "{question} asks the person to approve or deny a settings change; only their Approve or Deny in the app answers it"
    )]
    DecisionOnly {
        /// The question.
        question: NodeId,
    },
    /// Approve or Deny was given for a question that asks no settings change.
    #[error(
        "{question} asks no settings change, so it takes a written answer, not Approve or Deny"
    )]
    NotASettingsRequest {
        /// The question.
        question: NodeId,
    },
    /// `settings.db` refused or failed a decision on a settings request:
    /// nothing was applied and no answer was written.
    #[error(transparent)]
    SettingsDecision(Box<hylla_settings::SettingsError>),
    /// The board declares no column for a decided settings request to go to,
    /// so nothing was decided.
    #[error(
        "the board declares no column for the workflow event {event}, where a decided settings request goes; declare one, then decide again. Nothing was decided"
    )]
    NoDecidedColumn {
        /// The event whose column is read.
        event: &'static str,
    },
    /// `settings.db` holds the decision on a settings request, but its answer
    /// could not be written to the board yet, so the card still shows the ask.
    /// The decision stands and is never applied again; the answer is owed.
    #[error("{} The card could not be updated yet: {source}", decided_words(*.approved))]
    DecidedBoardBehind {
        /// The request's question.
        question: NodeId,
        /// What `settings.db` recorded: `true` for approved.
        approved: bool,
        /// Whether `settings.db` recorded this call's own decision; a call
        /// that only asked the same is not told it is its own.
        yours: bool,
        /// Why the board write failed.
        source: Box<WorkError>,
    },
    /// A bell notice that could not say what it is or what it opens.
    #[error("bell notice refused: {reason}")]
    BadNotice {
        /// What is wrong with it, in words.
        reason: String,
    },
    /// A draft that could not say what it is written for.
    #[error("draft refused: {reason}")]
    BadDraft {
        /// What is wrong with it, in words.
        reason: String,
    },
    /// An assignment that could not say what it assigns, or that the board's
    /// queue could not act on.
    #[error("assignment refused: {reason}")]
    BadAssignment {
        /// What is wrong with it, in words.
        reason: String,
    },
    /// A write of an assignment over a version that is not the one there.
    #[error("the assignment is at version {}: read it again before writing over it", current.as_deref().unwrap_or("none, it was never written"))]
    AssignmentDrift {
        /// The version there now; `None` when none was ever written.
        current: Option<String>,
    },
    /// `create` targeted an id that already exists; it never overwrites.
    #[error("work node already exists: {id}")]
    AlreadyExists {
        /// The existing id.
        id: NodeId,
    },
    /// A write anchored on a version that is no longer current: another
    /// writer changed the node first. Nothing was written.
    #[error("work node {id} is no longer at version {expected}: {what}")]
    Drift {
        /// The contested node.
        id: NodeId,
        /// The version uuid the caller revised from.
        expected: Uuid,
        /// What the other writer changed, in words: a card's column, pin,
        /// style or text, a column's order, or the node going.
        what: String,
    },
    /// A write to a Lean board anchored on a number the item no longer has:
    /// another write touched it first. `expected` is the `changed_seq` the
    /// writer gave (`None`: the item must not exist yet), `found` the one
    /// stored (`None`: no such item). Nothing was written; read it again.
    #[error(
        "board item {item} changed since it was read (expected {expected:?}, found {found:?}); nothing was written, read it again"
    )]
    LeanDrift {
        /// The item.
        item: String,
        /// The number the writer gave.
        expected: Option<i64>,
        /// The number stored.
        found: Option<i64>,
    },
    /// A version this node never had. What the caller sent is wrong, so no read
    /// of the board makes it right. Nothing was written.
    #[error("{version:?} is no version this node ever had")]
    UnknownVersion {
        /// The version as the caller sent it.
        version: String,
    },
    /// A thread the caller sent names one entry twice, so it cannot be a thread
    /// anyone read. Nothing was written.
    #[error("the thread given names one entry twice, so it is not the thread as read")]
    RepeatedThreadEntry,
    /// A thread the caller sent names an entry that is not on the card, or is
    /// empty while the card has entries. Nothing was written.
    #[error("the thread given is not the thread as read")]
    ThreadNotAsRead,
    /// A title was blank.
    #[error("title must not be empty")]
    EmptyTitle,
    /// A title was not one plain line; it is the line a notification shows.
    #[error("title must be one plain line: {reason}")]
    BadTitle {
        /// What was wrong.
        reason: &'static str,
    },
    /// A body was blank.
    #[error("{field} must not be empty")]
    EmptyBody {
        /// The blank field.
        field: &'static str,
    },
    /// A field was longer than its declared limit.
    #[error("{field} is {chars} characters; the declared limit is {max}")]
    TooLong {
        /// The field.
        field: &'static str,
        /// Its length, in characters.
        chars: usize,
        /// The declared limit.
        max: usize,
    },
    /// A corpus ref was malformed.
    #[error("bad ref: {reason}")]
    InvalidRef {
        /// What was wrong.
        reason: String,
    },
    /// A user-read record is incomplete or invalid.
    #[error("invalid user read: {reason}")]
    BadUserRead {
        /// What prevents recording the action.
        reason: String,
    },
    /// A work ref named no work node.
    #[error("work ref {id} does not exist")]
    UnknownRef {
        /// The missing id.
        id: NodeId,
    },
    /// A parent card named no work node.
    #[error("parent card {id} does not exist")]
    UnknownParent {
        /// The missing id.
        id: NodeId,
    },
    /// A card was asked to go under itself. Nothing was written.
    #[error("card {card} cannot go under itself; nothing was changed")]
    SelfParent {
        /// The card.
        card: NodeId,
    },
    /// A card was asked to go under a card that is already under it, which
    /// would make a loop. Nothing was written. It names no card: one on the
    /// way between them may be the person's alone.
    #[error("that card is already under this one, so this would make a loop; nothing was changed")]
    ParentLoop,
    /// The same ref was listed twice.
    #[error("ref listed twice: {what}")]
    DuplicateRef {
        /// The repeated ref.
        what: String,
    },
    /// A declared column name was blank.
    #[error("a declared column name must not be empty")]
    EmptyColumn,
    /// A card was placed in a column the registry does not declare.
    #[error("column {column:?} is not declared; declared: {declared:?}")]
    UndeclaredColumn {
        /// The refused column.
        column: String,
        /// What the registry declares.
        declared: Vec<String>,
    },
    /// A card was written into a column a removal marked: one still running,
    /// or one that stopped before it finished. Nothing was written; the
    /// column stays declared until its removal is run again.
    #[error(
        "the column {column} is being removed, or a removal of it was interrupted, so no card can go into it; nothing was written. If no removal is running, remove the column again to finish it"
    )]
    ColumnGoing {
        /// The column.
        column: String,
    },
    /// A branch name was blank.
    #[error("branch name must not be empty")]
    EmptyBranch,
    /// A key, column or branch name had leading or trailing whitespace; stored
    /// as given, `" x "` and `"x"` would be two lanes.
    #[error("name {name:?} has leading or trailing whitespace")]
    PaddedName {
        /// The refused name.
        name: String,
    },
    /// A run's card, whose column lives in its body, was handed to a board
    /// operation: a move would leave two disagreeing columns, and a direct
    /// answer would race its gate's.
    #[error("card {id} carries no board column; its column lives in its body")]
    NotABoardCard {
        /// The card.
        id: NodeId,
    },
    /// A question that already has an answer was answered again.
    #[error("question {question} is already answered by {answer}")]
    AlreadyAnswered {
        /// The question.
        question: NodeId,
        /// Its existing answer.
        answer: NodeId,
    },
    /// A delete would leave `by` pointing at a closed node. Nothing was closed;
    /// delete or re-point them first.
    #[error(
        "{node} is still pointed at by {}; nothing was deleted",
        pointed_at_by(by)
    )]
    StillReferenced {
        /// The node the delete would close.
        node: NodeId,
        /// The open nodes outside the delete that point at it, as far as the
        /// reader may see them. Empty when the reader may see none.
        by: Vec<NodeId>,
    },
    /// A card already on one branch was linked to another.
    #[error("card {card} is already on branch {linked:?}, not {requested:?}")]
    BranchConflict {
        /// The card.
        card: NodeId,
        /// Its current branch.
        linked: String,
        /// The branch asked for.
        requested: String,
    },
    /// An operation for one kind was handed a node of another.
    #[error("{id} is a {found:?}, expected a {expected:?}")]
    WrongKind {
        /// The node.
        id: NodeId,
        /// Kind the operation needs.
        expected: WorkNodeKind,
        /// Kind it has.
        found: WorkNodeKind,
    },
    /// An edge's endpoint kinds are not a legal pairing for its kind.
    #[error("edge {edge:?} does not admit {from:?} -> {to:?}")]
    IllegalEdge {
        /// Edge kind.
        edge: WorkEdgeKind,
        /// Source kind.
        from: WorkNodeKind,
        /// Target kind.
        to: WorkNodeKind,
    },
    /// A reached question's prepared historical read failed.
    #[error("cannot read question {question}: {source}")]
    QuestionRead {
        /// The question whose words cannot be shown.
        question: NodeId,
        /// The original typed read failure.
        #[source]
        source: std::sync::Arc<WorkError>,
    },
    /// A stored row is not a well-formed work node or edge.
    #[error("row {id} is not a well-formed work row: {reason}")]
    Corrupt {
        /// Offending row id.
        id: NodeId,
        /// What was wrong.
        reason: String,
    },
    /// A file to attach is not an absolute path to a readable regular file.
    #[error("cannot attach {path}: {reason}")]
    AttachmentPath {
        /// The path as given.
        path: String,
        /// What is wrong with it.
        reason: String,
    },
    /// A declared media type is not `type/subtype`.
    #[error("media type {media_type:?} is not type/subtype")]
    AttachmentMediaType {
        /// The refused value.
        media_type: String,
    },
    /// An attached file can no longer be read where it was attached.
    #[error(
        "the attached file {path} is gone ({reason}); it was moved or deleted after it was attached"
    )]
    AttachmentGone {
        /// Where it was.
        path: String,
        /// Why it cannot be read.
        reason: String,
    },
    /// A file larger than the declared limit, refused by its size before any
    /// of it is read.
    #[error(
        "{path} is {}, larger than the {} a board attachment may be; raise \"{}\" in Settings, or call hylla_settings_attachment_limits_set",
        attachment::plain_size(*size),
        attachment::plain_size(*max_bytes),
        hylla_settings::ATTACHMENT_LIMIT_NAME
    )]
    AttachmentTooLarge {
        /// The file.
        path: String,
        /// Its size in bytes.
        size: u64,
        /// The declared limit in bytes.
        max_bytes: u64,
    },
    /// An id named no attachment node.
    #[error("{id} is not an attachment")]
    UnknownAttachment {
        /// The id asked for.
        id: String,
    },
    /// A marked copy named a file that is not on the card it is sent on, so
    /// whoever reads the copy there could not reach what it was made from.
    #[error("{original} is not a file on card {card}, so a copy sent there cannot point at it")]
    CopyOfElsewhere {
        /// The file named as the original.
        original: NodeId,
        /// The card the copy is sent on.
        card: NodeId,
    },
    /// A marked copy is the very file it names as its original, so nothing
    /// was copied and the original would be marked as its own copy.
    #[error("the marked copy {path} is the original file itself")]
    CopyIsOriginal {
        /// The file given as both.
        path: String,
    },
    /// A marked copy named, as its original, itself or a file after it in the
    /// same write.
    #[error(
        "file {index} of this write cannot be a copy of file {of}: only an earlier file can be"
    )]
    CopyOfNotEarlier {
        /// The copy's place in the list.
        index: usize,
        /// The place it named.
        of: usize,
    },
    /// An attached file's bytes differ from the ones attached.
    #[error(
        "the attached file {path} changed since it was attached; attach it again to share the new version"
    )]
    AttachmentChanged {
        /// The file.
        path: String,
    },
    /// An attached file now lies where the attach policy refuses to read,
    /// such as inside `~/.ssh`.
    #[error("Hylla will not read the attached file {path}: {reason}")]
    AttachmentRefused {
        /// The file.
        path: String,
        /// Which rule refuses it.
        reason: String,
    },
    /// A file could not be linked, or read by its pin.
    #[error(transparent)]
    Link(#[from] LinkError),
    /// A board search query held no word to search for.
    #[error("the search text holds no word to search for")]
    EmptyQuery,
    /// A vector or mixed board search was asked of a host holding no board
    /// embeddings.
    #[error("vector and mixed board search need board embeddings, and none are wired here")]
    VectorSearchUnavailable,
    /// A board search cursor this search did not produce.
    #[error("{cursor:?} is not a board search cursor")]
    BadSearchCursor {
        /// The cursor as given.
        cursor: String,
    },
    /// The board changed since the page a cursor came from, so the next page
    /// would not continue it.
    #[error(
        "the board changed since that page (write {cursor_at}, now {board_at}); search again from the first page"
    )]
    SearchCursorStale {
        /// The write the cursor's page was read at.
        cursor_at: i64,
        /// The write the board is at now.
        board_at: i64,
    },
    /// A search query longer than the embedding model's declared input cap.
    #[error("the search text is over the embedding model's input cap of {cap} tokens{}", tokens.map(|t| format!(" ({t} tokens)")).unwrap_or_default())]
    QueryTooLong {
        /// The local count, when the cap was checked here.
        tokens: Option<usize>,
        /// The cap in force.
        cap: usize,
    },
    /// The board embedding model failed; nothing it would have written was.
    #[error("board embedding with {model} failed: {source}")]
    Embedding {
        /// The model's id.
        model: String,
        /// The failure.
        #[source]
        source: hylla_llm::LlmError,
    },
    /// A board vector handle whose store carries no vector index.
    #[error("this work.db handle carries no vector index")]
    VectorIndexAbsent,
    /// The work.db vector index and the embedding model disagree on width.
    #[error("the board vector index is {index} wide and the embedding model returns {model}")]
    VectorWidthMismatch {
        /// The index's width.
        index: NonZeroU32,
        /// The model's width.
        model: NonZeroU32,
    },
    /// A vector index needs a work.db file to open a second handle on.
    #[error("board vectors need a work.db file; this work graph has none")]
    VectorsNeedAFile,
    /// `feature` on a Compact board file is kept in a table only the file's
    /// own adapter reaches, and this graph was handed its storage whole.
    /// Nothing was read or written.
    #[error(
        "{feature} on a Compact board need the work.db file this graph did not open; nothing was read or written"
    )]
    CompactNeedsTheBoardFile {
        /// What the caller asked for.
        feature: &'static str,
    },
    /// A search leg returned a row from outside this board's artifact and
    /// branch; the search stops rather than pass on another board's content.
    #[error(
        "a board search read {id}, which is not on this board; nothing from another board is returned"
    )]
    SearchOutOfScope {
        /// The foreign row.
        id: NodeId,
    },
    /// A similarity threshold that is not a cosine similarity (-1 to 1).
    #[error("a board similarity threshold is a number from -1 to 1, not {value}")]
    BadSimilarityThreshold {
        /// The threshold given.
        value: f64,
    },
    /// Mixed search was asked with both leg weights 0, so nothing could rank.
    #[error("mixed board search weighs both keyword and vector at 0, so it can rank nothing")]
    NoWeightedSearchLeg,
    /// The keyword index named a page of hits it had returned already, so
    /// reading every hit cannot go on and a list would be short.
    #[error(
        "the keyword index named a page of hits it had already returned, so the search cannot read every hit"
    )]
    KeywordCursorRepeats,
    /// The corpus search stage the board search runs through failed.
    #[error(transparent)]
    Search(#[from] hylla_search::SearchError),
    /// More rows than one exact vector scan can name.
    #[error("the board holds {rows} rows, more than one exact vector scan can rank")]
    BoardTooLargeForVectorScan {
        /// Open rows in work.db.
        rows: usize,
    },
    /// A recipient name is blank, padded, or listed twice: stored as given,
    /// `" x"` and `"x"` would be two people, and a repeat two deliveries.
    #[error("recipient {name:?} is refused: {reason}")]
    BadRecipient {
        /// The refused name.
        name: String,
        /// What is wrong with it.
        reason: &'static str,
    },
    /// Recipients were named on a kind nobody is sent: only a card, comment,
    /// question or answer goes to anyone.
    #[error("a {kind:?} is not sent to anyone, so it takes no recipients")]
    RecipientsNotTaken {
        /// The kind that was given recipients.
        kind: WorkNodeKind,
    },
    /// A label or notify flag was given to a kind that is not a thread entry
    /// or is never sent.
    #[error("a {kind:?} takes no {field}")]
    EntryMetaNotTaken {
        /// The kind it was given to.
        kind: WorkNodeKind,
        /// `label` or `notify`.
        field: &'static str,
    },
    /// A kind, colour or label a reader could not tell from another: blank,
    /// padded, or holding a control character.
    #[error("{field} {tag:?} must be non-empty, unpadded and free of control characters")]
    BadTag {
        /// Which field: `kind`, `colour` or `label`.
        field: &'static str,
        /// The refused value.
        tag: String,
    },
    /// A question's terminal name is one the desktop app never writes.
    #[error("terminal name {name:?} is refused: {reason}")]
    BadTerminal {
        /// The refused name.
        name: String,
        /// What is wrong with it.
        reason: &'static str,
    },
    /// The clock read as no date RFC 3339 can write.
    #[error("the clock cannot be written as a date: {reason}")]
    Clock {
        /// Why.
        reason: String,
    },
    /// The storage write-contention declaration is absent or invalid.
    #[error(transparent)]
    Config(#[from] ConfigError),
    /// Snapshot arithmetic failure.
    #[error(transparent)]
    Model(#[from] ModelError),
    /// Storage failure.
    #[error(transparent)]
    Storage(#[from] StorageError),
}

/// Author and uuid ride in the row's content because the storage row has no
/// columns for them; the body stays in the same text so FTS reaches it.
/// The three card fields are optional because every other kind, and a run's
/// card, carries none of them.
#[derive(Serialize, Deserialize)]
struct Payload {
    uuid: Uuid,
    author: String,
    /// Absent on a row written before ids were kept, which reads as it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    author_id: Option<String>,
    body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    column: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    branch: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    refs: Vec<CorpusRef>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    archived: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    attachment: Option<AttachmentFile>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    escalated: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    to: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sent_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    receipt: Option<ReceiptRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    user_read: Option<UserReadRecord>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pinned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    card_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    colour: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    notify: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    change: Option<BoardChange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    order: Option<Vec<NodeId>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    removing: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    terminal: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    notice: Option<NoticeRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    settings_approval: Option<SettingsApproval>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    links: Vec<Link>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    editors: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    project_owned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    draft: Option<DraftRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    assignment: Option<AssignmentRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    queue_event: Option<QueueEvent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    question_words: Option<AnsweredWords>,
}

impl Payload {
    fn of(node: &WorkNode) -> Self {
        Self {
            uuid: node.uuid,
            author: node.author.as_str().to_owned(),
            author_id: node.author.id().map(str::to_owned),
            body: node.body.clone(),
            title: node.title.clone(),
            column: node.column.clone(),
            branch: node.branch.clone(),
            refs: node.refs.clone(),
            archived: node.archived,
            attachment: node.attachment.clone(),
            escalated: node.escalated,
            to: node.to.clone(),
            sent_at: node.sent_at.clone(),
            receipt: node.receipt.clone(),
            user_read: node.user_read.clone(),
            pinned: node.pinned,
            card_kind: node.card_kind.clone(),
            colour: node.colour.clone(),
            label: node.label.clone(),
            notify: node.notify,
            change: node.change.clone(),
            order: node.order.clone(),
            removing: node.removing.clone(),
            terminal: node.terminal.clone(),
            notice: node.notice.clone(),
            settings_approval: node.settings_approval.clone(),
            links: node.links.clone(),
            editors: node.editors.clone(),
            project_owned: node.project_owned,
            draft: node.draft.clone(),
            assignment: node.assignment.clone(),
            queue_event: node.queue_event.clone(),
            question_words: node.question_words.clone(),
        }
    }
}

/// Refuses a tag a reader could not tell from another: blank, padded, or
/// holding a control character. Which tags exist is the caller's declaration.
fn checked_tag(field: &'static str, tag: Option<&str>) -> Result<(), WorkError> {
    let Some(tag) = tag else {
        return Ok(());
    };
    if tag.trim().is_empty() || tag.trim() != tag || tag.chars().any(char::is_control) {
        return Err(WorkError::BadTag {
            field,
            tag: tag.to_owned(),
        });
    }
    Ok(())
}

/// Refuses a recipient list a reader could not tell apart from another:
/// a blank or padded name, or one listed twice.
///
/// # Errors
/// [`WorkError::BadRecipient`] naming the first refused name.
pub fn check_recipients(to: &[String]) -> Result<(), WorkError> {
    match hylla_config::recipient_refusal(to) {
        Some(refused) => Err(WorkError::BadRecipient {
            name: refused.name,
            reason: refused.reason,
        }),
        None => Ok(()),
    }
}

/// Now, as RFC 3339 in UTC: the one clock every time a work row keeps is
/// read from, so an attachment and an item sent together agree.
pub(crate) fn now_rfc3339() -> Result<String, String> {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .map_err(|e| e.to_string())
}

fn is_rfc3339(at: &str) -> bool {
    time::OffsetDateTime::parse(at, &time::format_description::well_known::Rfc3339).is_ok()
}

/// The key of the one receipt for `(item, recipient, stage)`. Each part is
/// escaped so neither the path separator nor the joiner inside one part can
/// make two triples read as one.
fn receipt_key(item: &str, recipient: &str, stage: ReceiptStage) -> String {
    let part = |s: &str| {
        s.replace('%', "%25")
            .replace('/', "%2F")
            .replace('.', "%2E")
    };
    format!(
        "{}.{}.{}",
        part(item),
        part(recipient),
        part(stage.as_str())
    )
}

/// The title and text of the question a board card asks about itself. A card
/// with no text asks its title alone, since a question needs a body.
///
/// # Errors
/// [`WorkError::EmptyTitle`] for a card with no title: only a run's card lacks
/// one, and it answers through its gate.
pub fn card_question_text(title: Option<&str>, body: &str) -> Result<(String, String), WorkError> {
    let title = title.ok_or(WorkError::EmptyTitle)?;
    let body = if body.trim().is_empty() { title } else { body };
    Ok((title.to_owned(), body.to_owned()))
}

/// Refuses a repeated corpus ref, as every write carrying refs does; public so
/// a batch can be checked whole before any of it lands.
///
/// # Errors
/// [`WorkError::DuplicateRef`].
pub fn check_corpus_refs(refs: &[CorpusRef]) -> Result<(), WorkError> {
    refuse_duplicate_refs(refs)
}

/// Refuses a repeated corpus ref; a second copy would read as two pointers.
fn refuse_duplicate_refs(refs: &[CorpusRef]) -> Result<(), WorkError> {
    for (i, r) in refs.iter().enumerate() {
        if refs[..i].contains(r) {
            return Err(WorkError::DuplicateRef {
                what: format!("{}@{} {:?}", r.artifact_id, r.branch, r.target()),
            });
        }
    }
    Ok(())
}

fn encode(id: &NodeId, payload: &Payload) -> Result<String, WorkError> {
    serde_json::to_string(payload).map_err(|e| WorkError::Corrupt {
        id: id.clone(),
        reason: e.to_string(),
    })
}

/// A branch name becomes one key segment; `/` is the path separator and `%`
/// the escape, so both are escaped and distinct branches keep distinct ids.
fn branch_key(branch: &str) -> String {
    branch.replace('%', "%25").replace('/', "%2F")
}

/// The key of `column`'s order node: the column name as one key segment,
/// escaped as a branch is, behind a prefix so no name reads as `.` or `..`.
fn order_key(column: &str) -> String {
    format!("column-{}", branch_key(column))
}

fn refuse_padded(name: &str) -> Result<(), WorkError> {
    if name.trim() == name {
        Ok(())
    } else {
        Err(WorkError::PaddedName {
            name: name.to_owned(),
        })
    }
}

/// A node a guarded write creates alongside its gated node.
struct Mint {
    node: WorkNode,
    key: String,
}

/// Where an answer that settles its question puts the card the question is
/// on, in the same write: a decided settings request no longer waits on the
/// person.
pub(crate) struct Settle<'a> {
    /// The declared column the card goes to.
    pub(crate) column: &'a str,
    /// The board's declared columns.
    pub(crate) columns: &'a DeclaredColumns,
    /// The thread line's words for the move.
    pub(crate) line: String,
    /// The columns whose cards are the person's alone, which decide what the
    /// line may keep of those words.
    pub(crate) private: BTreeSet<String>,
    /// The card's body from now on: what was decided, never the ask, which
    /// the question still holds.
    pub(crate) body: String,
}

/// A new node created in the same write as a new node it goes with, with its
/// own outgoing links.
#[derive(Clone)]
struct Rider {
    node: WorkNode,
    key: String,
    links: Vec<(WorkEdgeKind, NodeId)>,
}

/// An item's links made ready for its write: what it stores, the files it
/// attaches, and the `refers_to` edges it carries.
#[derive(Default)]
struct ResolvedLinks {
    links: Vec<Link>,
    riders: Vec<Rider>,
    edges: Vec<(WorkEdgeKind, NodeId)>,
}

impl ResolvedLinks {
    /// `kept` as stored, then `added` as resolved: the `refers_to` edges cover both, so the
    /// edit closes no edge a kept link still holds.
    fn joined(kept: Vec<Link>, added: ResolvedLinks) -> Self {
        let mut edges: Vec<(WorkEdgeKind, NodeId)> = Vec::new();
        for link in &kept {
            let target = match &link.target {
                LinkTarget::Card { id } | LinkTarget::Comment { id, .. } => id,
                LinkTarget::File { .. } | LinkTarget::Person { .. } => continue,
            };
            if !edges.iter().any(|(_, id)| id == target) {
                edges.push((WorkEdgeKind::RefersTo, target.clone()));
            }
        }
        for edge in added.edges {
            if !edges.iter().any(|(_, id)| *id == edge.1) {
                edges.push(edge);
            }
        }
        let mut links = kept;
        links.extend(added.links);
        Self {
            links,
            riders: added.riders,
            edges,
        }
    }
}

/// How an edit changes a card's links.
enum LinkChange {
    /// These links replace every one the card holds.
    Replace(ItemLinks),
    /// These join, and the links under these keys go; every other link stays as stored.
    ByKey { add: ItemLinks, remove: Vec<String> },
}

/// The edges of one kind an edit of an existing node opens and closes in the
/// edit's own write, so the edges always say what the edit says: a linked
/// target cannot be deleted, an unlinked one is not held, and a card is
/// under exactly the parent its last re-parent named.
#[derive(Clone)]
struct EdgeMoves {
    from: NodeId,
    kind: WorkEdgeKind,
    open: Vec<NodeId>,
    close: Vec<Edge>,
}

impl EdgeMoves {
    fn is_empty(&self) -> bool {
        self.open.is_empty() && self.close.is_empty()
    }
}

/// Whether `links` link the card or comment `id`.
fn links_item(links: &[Link], id: &NodeId) -> bool {
    links.iter().any(|l| match &l.target {
        LinkTarget::Card { id: to } | LinkTarget::Comment { id: to, .. } => to == id,
        LinkTarget::File { .. } | LinkTarget::Person { .. } => false,
    })
}

/// Whether `e` is drift on the column node `guard` read.
fn drift_on(e: &WorkError, guard: &ColumnGuard) -> bool {
    matches!(e, WorkError::Drift { id, .. } if *id == guard.id)
}

/// The retries a write makes after another writer landed first: a card write
/// whose column another card entered, each on the column's node read again,
/// or a write aimed at a snapshot another writer took, rebuilt above it.
/// Each one means another write landed, never a stall, so none waits before
/// it; they go on for as long as the DECLARED lock policy lets one write wait
/// on a lock (every attempt's wait and the backoff between them), then the
/// last refusal is returned. A graph with no declared policy waits on
/// nothing, so its first refusal is returned.
pub(crate) struct WriteRetry {
    policy: Option<WriteContention>,
    started: std::time::Instant,
}

impl WriteRetry {
    pub(crate) fn new(policy: Option<WriteContention>) -> Self {
        Self {
            policy,
            started: std::time::Instant::now(),
        }
    }

    /// The whole wait `policy` lets one write spend on a lock.
    fn budget(policy: &WriteContention) -> std::time::Duration {
        let attempts = policy.max_attempts().get();
        let waits = policy.busy_timeout().saturating_mul(attempts);
        (1..attempts).fold(waits, |total, made| {
            total.saturating_add(policy.policy().backoff_after(made))
        })
    }

    /// Whether to build the write again after another writer landed first.
    pub(crate) fn again(&self) -> bool {
        self.policy
            .is_some_and(|policy| self.started.elapsed() < Self::budget(&policy))
    }
}

/// A column's own node as a card write into the column read it: the write
/// lands with the node's next version, anchored on this one, so it cannot
/// land once a removal has marked the column.
#[derive(Debug, Clone)]
pub(crate) struct ColumnGuard {
    column: String,
    id: NodeId,
    key: String,
    /// The node and the stored row it was read from; `None` while the column
    /// has no node yet, which the write then creates.
    read: Option<(WorkNode, Node)>,
}

impl ColumnGuard {
    /// The node's next version, written by `author`. A write passes only a
    /// column no removal is taking, so any older mark is cleared.
    fn next(&self, author: &Author) -> WorkNode {
        let mut next = match &self.read {
            Some((node, _)) => node.clone(),
            None => WorkNode::fresh(
                self.id.clone(),
                WorkNodeKind::Column,
                author.clone(),
                self.column.clone(),
            ),
        };
        next.author = author.clone();
        next.removing = None;
        next.uuid = Uuid::new_v4();
        next
    }

    /// The anchor the write's batch carries for the node, when it exists.
    fn anchor(&self) -> Option<(NodeId, VeracityAnchor)> {
        self.read.as_ref().map(|(_, row)| {
            (
                self.id.clone(),
                VeracityAnchor {
                    expected_snapshot_start: row.version.snapshot_start,
                    expected_content_hash: row.core.content_fingerprint(),
                },
            )
        })
    }
}

fn expect_kind(node: &WorkNode, expected: WorkNodeKind) -> Result<(), WorkError> {
    expect_kind_of(&node.id, node.kind, expected)
}

/// [`expect_kind`] for a node not yet written: `id` of kind `found`.
fn expect_kind_of(
    id: &NodeId,
    found: WorkNodeKind,
    expected: WorkNodeKind,
) -> Result<(), WorkError> {
    if found == expected {
        Ok(())
    } else {
        Err(WorkError::WrongKind {
            id: id.clone(),
            expected,
            found,
        })
    }
}

fn decode(node: &Node) -> Result<WorkNode, WorkError> {
    let corrupt = |reason: String| WorkError::Corrupt {
        id: node.core.id.clone(),
        reason,
    };
    let kind = WorkNodeKind::from_token(&node.core.kind)
        .ok_or_else(|| corrupt(format!("unknown kind {:?}", node.core.kind)))?;
    let content = node
        .core
        .content
        .as_deref()
        .ok_or_else(|| corrupt("no content".to_owned()))?;
    let payload: Payload =
        serde_json::from_str(content).map_err(|e| corrupt(format!("payload: {e}")))?;
    let author = Author::new(payload.author).map_err(|e| corrupt(e.to_string()))?;
    let author = match payload.author_id {
        Some(id) if id.trim().is_empty() => {
            return Err(corrupt("author id is blank".to_owned()));
        }
        Some(id) => author.with_id(id),
        None => author,
    };
    for r in &payload.refs {
        r.validate().map_err(|e| corrupt(e.to_string()))?;
    }
    // An attachment node without its file, or a file on any other kind, is a
    // row no write here makes.
    match (&payload.attachment, kind == WorkNodeKind::Attachment) {
        (Some(file), true) => file.validate().map_err(corrupt)?,
        (None, false) => {}
        (None, true) => return Err(corrupt("attachment node carries no file".to_owned())),
        (Some(_), false) => return Err(corrupt(format!("{kind:?} node carries a file"))),
    }
    if payload.escalated && kind != WorkNodeKind::Comment {
        return Err(corrupt(format!("{kind:?} node is marked an escalation")));
    }
    if !kind.takes_recipients() && !payload.to.is_empty() {
        return Err(corrupt(format!("{kind:?} node names recipients")));
    }
    check_recipients(&payload.to).map_err(|e| corrupt(e.to_string()))?;
    match &payload.sent_at {
        Some(_) if !kind.is_item() => {
            return Err(corrupt(format!("{kind:?} node carries a send time")));
        }
        Some(at) if !is_rfc3339(at) => {
            return Err(corrupt(format!("send time {at:?} is not RFC 3339")));
        }
        _ => {}
    }
    match (&payload.receipt, kind == WorkNodeKind::Receipt) {
        (Some(r), true) => {
            check_recipients(std::slice::from_ref(&r.to)).map_err(|e| corrupt(e.to_string()))?;
            if r.to != author.as_str() {
                return Err(corrupt(format!(
                    "receipt for {:?} is written by {:?}; a receipt is its recipient's own",
                    r.to,
                    author.as_str()
                )));
            }
            if !is_rfc3339(&r.at) {
                return Err(corrupt(format!("receipt time {:?} is not RFC 3339", r.at)));
            }
        }
        (None, false) => {}
        (None, true) => return Err(corrupt("receipt node carries no record".to_owned())),
        (Some(_), false) => return Err(corrupt(format!("{kind:?} node carries a receipt"))),
    }
    match (&payload.user_read, kind == WorkNodeKind::UserRead) {
        (Some(record), true) => record.check().map_err(|error| corrupt(error.to_string()))?,
        (None, false) => {}
        (None, true) => return Err(corrupt("user-read node carries no typed record".to_owned())),
        (Some(_), false) => return Err(corrupt(format!("{kind:?} node carries a user read"))),
    }
    if kind != WorkNodeKind::Card
        && (payload.pinned || payload.card_kind.is_some() || payload.colour.is_some())
    {
        return Err(corrupt(format!("{kind:?} node carries a card's look")));
    }
    if payload.project_owned && (kind != WorkNodeKind::Card || payload.column.is_none()) {
        return Err(corrupt(
            "only a board card can belong to the project".to_owned(),
        ));
    }
    if kind != WorkNodeKind::Card && !payload.editors.is_empty() {
        return Err(corrupt(format!("{kind:?} node names editors")));
    }
    check_recipients(&payload.editors).map_err(|e| corrupt(e.to_string()))?;
    if !kind.is_entry() && payload.label.is_some() {
        return Err(corrupt(format!("{kind:?} node carries an entry label")));
    }
    if !kind.is_item() && payload.notify.is_some() {
        return Err(corrupt(format!("{kind:?} node says whether it notifies")));
    }
    if kind != WorkNodeKind::Comment && payload.change.is_some() {
        return Err(corrupt(format!("{kind:?} node records a board change")));
    }
    for (field, tag) in [
        ("kind", &payload.card_kind),
        ("colour", &payload.colour),
        ("label", &payload.label),
    ] {
        checked_tag(field, tag.as_deref()).map_err(|e| corrupt(e.to_string()))?;
    }
    let order = match (payload.order, kind == WorkNodeKind::Order) {
        (Some(ids), true) => Some(ids),
        (None, false) => None,
        (None, true) => return Err(corrupt("order node carries no order".to_owned())),
        (Some(_), false) => return Err(corrupt(format!("{kind:?} node carries an order"))),
    };
    if kind != WorkNodeKind::Column && payload.removing.is_some() {
        return Err(corrupt(format!("{kind:?} node marks a column removal")));
    }
    match &payload.terminal {
        Some(_) if kind != WorkNodeKind::Question => {
            return Err(corrupt(format!("{kind:?} node names a terminal")));
        }
        Some(name) => {
            if let Some(reason) = hylla_config::terminal_identity_refusal(name) {
                return Err(corrupt(format!("terminal name {name:?} is {reason}")));
            }
        }
        None => {}
    }
    match (&payload.notice, kind == WorkNodeKind::Notice) {
        (Some(record), true) => record.check().map_err(|e| corrupt(e.to_string()))?,
        (None, false) => {}
        (None, true) => return Err(corrupt("notice node carries no record".to_owned())),
        (Some(_), false) => return Err(corrupt(format!("{kind:?} node carries a notice"))),
    }
    match (&payload.settings_approval, kind) {
        (None, _)
        | (Some(SettingsApproval::Request { .. }), WorkNodeKind::Question)
        | (Some(SettingsApproval::Decision { .. }), WorkNodeKind::Answer) => {}
        (Some(_), other) => {
            return Err(corrupt(format!(
                "{other:?} node carries a settings request or decision it cannot"
            )));
        }
    }
    if payload.question_words.is_some() && kind != WorkNodeKind::Answer {
        return Err(corrupt(format!("{kind:?} node carries a question's words")));
    }
    match (&payload.draft, kind == WorkNodeKind::Draft) {
        (Some(record), true) => record.check().map_err(|e| corrupt(e.to_string()))?,
        (None, false) => {}
        (None, true) => return Err(corrupt("draft node carries no record".to_owned())),
        (Some(_), false) => return Err(corrupt(format!("{kind:?} node carries a draft"))),
    }
    match (&payload.assignment, kind == WorkNodeKind::Assignment) {
        (Some(record), true) => record.check().map_err(|e| corrupt(e.to_string()))?,
        (None, false) => {}
        (None, true) => return Err(corrupt("assignment node carries no record".to_owned())),
        (Some(_), false) => return Err(corrupt(format!("{kind:?} node carries an assignment"))),
    }
    match (&payload.queue_event, kind == WorkNodeKind::QueueEvent) {
        (Some(event), true) => event.check().map_err(|e| corrupt(e.to_string()))?,
        (None, false) => {}
        (None, true) => return Err(corrupt("queue event node carries no record".to_owned())),
        (Some(_), false) => return Err(corrupt(format!("{kind:?} node carries a queue event"))),
    }
    if !payload.links.is_empty() && !carries_links(kind) {
        return Err(corrupt(format!("{kind:?} node carries links")));
    }
    check_link_keys(payload.links.iter().map(|l| l.key.as_str()))
        .map_err(|e| corrupt(e.to_string()))?;
    Ok(WorkNode {
        id: node.core.id.clone(),
        uuid: payload.uuid,
        kind,
        author,
        body: payload.body,
        title: payload.title,
        column: payload.column,
        branch: payload.branch,
        refs: payload.refs,
        archived: payload.archived,
        attachment: payload.attachment,
        escalated: payload.escalated,
        to: payload.to,
        sent_at: payload.sent_at,
        receipt: payload.receipt,
        user_read: payload.user_read,
        pinned: payload.pinned,
        card_kind: payload.card_kind,
        colour: payload.colour,
        label: payload.label,
        notify: payload.notify,
        change: payload.change,
        order,
        removing: payload.removing,
        terminal: payload.terminal,
        notice: payload.notice,
        settings_approval: payload.settings_approval,
        links: payload.links,
        editors: payload.editors,
        project_owned: payload.project_owned,
        draft: payload.draft,
        assignment: payload.assignment,
        queue_event: payload.queue_event,
        question_words: payload.question_words,
    })
}

/// Opens the adapter a `work.db` at `path` runs on, carrying the
/// write-contention policy `cascade` declares.
///
/// This and [`WorkGraph`]'s own second handles are the only production opens
/// of the board file. With [`open_in_memory`] they are the only production
/// opens in the [`StoreRole::Work`] role, which lets the schema open accept a
/// Compact stamp. The lint check `cargo xtask board-open-sites` fails when
/// another production open appears.
///
/// Separate handles and processes share one `work.db`; without a declared lock
/// wait a rival's write surfaces as an error instead of a wait, and the adapter
/// has no bound of its own to choose. The policy is adapter-specific and has no
/// place on the port, so the choice of adapter is made here and erased the
/// moment [`WorkGraph`] takes it; the graph keeps only the policy.
///
/// # Errors
/// [`WorkError::Config`] naming the key for an undeclared or invalid policy,
/// resolved before the file is touched; storage open failure.
pub async fn open_sqlite_at(
    path: &Utf8Path,
    cascade: &Cascade,
) -> Result<SqliteStorage, WorkError> {
    let policy = WriteContention::from(hylla_settings::declared_lock_policy(cascade)?);
    let storage = SqliteStorage::open_local_as(path.as_std_path(), StoreRole::Work)
        .await
        .map_err(StorageError::from)?;
    storage
        .configure_write_contention(policy)
        .await
        .map_err(StorageError::from)?;
    // Every board surface and agent server shares this file; under the
    // rollback journal one long board read stalls every write to it.
    storage
        .use_write_ahead_log()
        .await
        .map_err(StorageError::from)?;
    Ok(storage)
}

/// Opens an in-memory board: the adapter in the [`StoreRole::Work`] role with
/// no file behind it, for a host that serves a board it does not keep.
///
/// # Errors
/// Storage open failure.
pub async fn open_in_memory() -> Result<SqliteStorage, WorkError> {
    Ok(SqliteStorage::open_in_memory_as(StoreRole::Work)
        .await
        .map_err(StorageError::from)?)
}

/// The refusal of `feature` on a Lean board file, whose reads and writes are
/// not built yet. The ordinary open refuses a Lean file. A graph opened for
/// Lean writes returns this for each action not built on Lean yet.
pub(crate) fn lean_not_built(feature: &'static str) -> WorkError {
    WorkError::Storage(StorageError::NotBuiltForLean { feature })
}

fn addressed_route(row: &Node) -> Result<hylla_storage::WorkAddressedRoute, WorkError> {
    let node = decode(row)?;
    let mut recipients: BTreeSet<String> = node.to.into_iter().collect();
    if let Some(BoardChange::Recipients { added, .. }) = node.change {
        recipients.extend(added);
    }
    let mut payload: serde_json::Value =
        serde_json::from_str(row.core.content.as_deref().unwrap_or_default()).map_err(|error| {
            WorkError::Corrupt {
                id: row.core.id.clone(),
                reason: error.to_string(),
            }
        })?;
    if node.kind != WorkNodeKind::Card || node.column.is_some() {
        payload["body"] = serde_json::Value::String(String::new());
    }
    Ok(hylla_storage::WorkAddressedRoute {
        node_id: row.core.id.clone(),
        snapshot_start: row.version.snapshot_start,
        validation_content: payload.to_string(),
        recipients: recipients.into_iter().collect(),
    })
}

struct ReceiptProjectionFailure {
    generation: i64,
    id: NodeId,
    reason: String,
}

/// The work graph over one storage handle.
pub struct WorkGraph {
    #[cfg(test)]
    after_vector_scan: Option<search::ScanPause>,
    storage: Arc<dyn Storage>,
    artifact: ArtifactRef,
    scope: Scope,
    /// The folder `work.db` lives in, which is Hylla's data folder: no file in
    /// it is ever attached or read back. `None` for storage with no folder.
    hylla_data: Option<std::path::PathBuf>,
    /// The `work.db` file, so a second handle with a vector index can open it.
    /// `None` for storage handed in whole.
    path: Option<camino::Utf8PathBuf>,
    /// Where each writer's id is looked up and kept, so every node written
    /// stores the id its writer's name means. `None` writes a writer's id only
    /// when the caller gave one.
    author_ids: Option<hylla_settings::SettingsDb>,
    /// The lock policy `work.db` was opened under, which also bounds how
    /// long a card write re-reads a column other cards keep landing in.
    /// `None` for storage handed in whole, which declared nothing here.
    lock: Option<WriteContention>,
    /// The adapter `storage` is, when this graph opened `work.db` itself, for
    /// what only a file can answer: whether it holds a vector index yet.
    file: Option<Arc<SqliteStorage>>,
    // One corrupt generation must not make every channel tick scan receipt history.
    receipt_projection_failure: Arc<tokio::sync::Mutex<Option<ReceiptProjectionFailure>>>,
    addressed_projection_failure: Arc<tokio::sync::Mutex<Option<ReceiptProjectionFailure>>>,
    /// The board [`board_head`](Self::board_head) last built, moved forward
    /// on each call. Its lock also keeps two readers from reading the same
    /// change twice.
    board: tokio::sync::Mutex<Option<BoardHead>>,
    /// The stored shape of the board file, as its storage reported at open.
    format: BoardFormat,
    /// Edge kinds a read met that this build does not know, shared with
    /// every view this graph builds.
    unknown_edge_kinds: Arc<UnknownEdgeKinds>,
}

/// Edge kinds a read met that this build does not know, each held once with
/// whether a host was told of it yet. A later build may write a kind this one
/// does not know; a read skips such an edge and notes its kind here.
#[derive(Default)]
struct UnknownEdgeKinds(std::sync::Mutex<BTreeMap<String, bool>>);

impl UnknownEdgeKinds {
    fn note(&self, kind: &str) {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entry(kind.to_owned())
            .or_insert(false);
    }

    fn take_unreported(&self) -> Vec<String> {
        let mut met = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        met.iter_mut()
            .filter(|(_, told)| !**told)
            .map(|(kind, told)| {
                *told = true;
                kind.clone()
            })
            .collect()
    }
}

/// `rows` as typed edges. An edge of a kind this build does not know is left
/// out and its kind noted in `unknown`, so a board a later build wrote still
/// reads. An edge with no kind is corrupt.
fn decode_edges<'a>(
    rows: impl IntoIterator<Item = &'a Edge>,
    unknown: &UnknownEdgeKinds,
) -> Result<Vec<WorkEdge>, WorkError> {
    let mut edges = Vec::new();
    for e in rows {
        let text = e
            .relation_kind
            .as_deref()
            .filter(|text| !text.is_empty())
            .ok_or_else(|| WorkError::Corrupt {
                id: e.from.clone(),
                reason: format!("unknown edge kind {:?}", e.relation_kind),
            })?;
        match WorkEdgeKind::from_token(text) {
            Some(kind) => edges.push(WorkEdge {
                from: e.from.clone(),
                kind,
                to: e.to.clone(),
            }),
            None => unknown.note(text),
        }
    }
    Ok(edges)
}

impl WorkGraph {
    /// The stored shape of the board file this graph opened, read from its
    /// stamp at open. Every Legacy-or-Compact choice in the graph reads this.
    #[must_use]
    pub fn format(&self) -> BoardFormat {
        self.format
    }

    /// Starts or drains adapter reader intervals for an owned measurement.
    pub fn observe_reads(
        &self,
        enabled: bool,
    ) -> Option<Vec<(std::time::Instant, std::time::Instant)>> {
        self.file.as_ref().map(|store| store.observe_reads(enabled))
    }

    /// Reader gate, blocking-pool queue and operation nanoseconds, when observed.
    #[must_use]
    pub fn reader_timing(&self) -> Option<(u64, u64, u64)> {
        self.file.as_ref().map(|store| {
            let timing = store.read_timing();
            (timing.gate_ns, timing.queue_ns, timing.operation_ns)
        })
    }

    /// Full node payload rows mapped by the owned adapter, including buffered rows.
    /// `None` means supplied storage has no observer here.
    #[must_use]
    pub fn reader_payload_row_count(&self) -> Option<u64> {
        self.file
            .as_ref()
            .map(|store| store.reader_payload_row_count())
    }

    /// SQLite VM steps the owned adapter's stream, keyword and card-place reads
    /// ran. `None` means supplied storage has no observer here.
    #[must_use]
    pub fn reader_vm_step_count(&self) -> Option<u64> {
        self.file.as_ref().map(|store| store.reader_vm_step_count())
    }

    /// Successful CAS transactions observed by the owned adapter.
    #[must_use]
    pub fn cas_commit_count(&self) -> Option<u64> {
        self.file.as_ref().map(|store| store.cas_commit_count())
    }

    /// Reader high-water aggregate dispatches, not all work SQL. Includes `head`.
    /// `None` means supplied storage has no observer here. Token probes are excluded.
    #[must_use]
    pub fn reader_high_water_query_count(&self) -> Option<u64> {
        self.file
            .as_ref()
            .map(|store| store.reader_high_water_query_count())
    }

    /// Cumulative adapter retry observations when this graph opened `work.db`.
    ///
    /// Includes reads and writes, not SQLite's internal busy waits. `None` means
    /// storage was supplied through the port, so its observations are unavailable.
    /// Concurrent snapshots are not one atomic sample.
    #[must_use]
    pub fn lock_retry_snapshot(&self) -> Option<RetrySnapshot> {
        self.file.as_ref().map(|store| store.lock_retry_snapshot())
    }

    /// Opens `work.db` at the path hylla-config resolves.
    ///
    /// # Errors
    /// As [`open_at`](Self::open_at).
    pub async fn open(dirs: &DataDirs, cascade: &Cascade) -> Result<Self, WorkError> {
        Self::open_at(&dirs.work_db().path, cascade).await
    }

    /// Opens a work db at an explicit path under the write-contention policy
    /// `cascade` declares.
    ///
    /// # Errors
    /// As [`open_sqlite_at`]; plus schema failure.
    pub async fn open_at(path: &Utf8Path, cascade: &Cascade) -> Result<Self, WorkError> {
        let storage = Arc::new(open_sqlite_at(path, cascade).await?);
        let lock = storage.write_contention();
        let mut graph = Self::from_storage(Arc::clone(&storage) as Arc<dyn Storage>).await?;
        graph.hylla_data = path.parent().map(|dir| dir.as_std_path().to_path_buf());
        graph.path = Some(path.to_owned());
        graph.lock = lock;
        graph.file = Some(storage);
        Ok(graph)
    }

    /// The width of the board's vector index in `work.db`, `None` while it
    /// holds none. Only reads, so it never waits on another writer's lock:
    /// a host asks it to say meaning search is getting ready rather than make
    /// the index on the spot.
    ///
    /// # Errors
    /// An index whose width cannot be read; storage failure.
    pub async fn vector_index_width(&self) -> Result<Option<NonZeroU32>, WorkError> {
        let Some(file) = &self.file else {
            return Ok(self.storage.vector().map(|index| index.dim()));
        };
        let width = file
            .stored_vector_width()
            .await
            .map_err(StorageError::from)?;
        Ok(width
            .and_then(|w| u32::try_from(w).ok())
            .and_then(NonZeroU32::new))
    }

    /// The embedding rows `work.db`'s open left open because their history
    /// is corrupt, `None` when there were none or when the storage was handed
    /// in whole. The board opened anyway; a write that closes such a row's
    /// node refuses.
    #[must_use]
    pub fn embedding_sweep_warning(&self) -> Option<hylla_storage_sqlite::EmbeddingSweepWarning> {
        self.file
            .as_ref()
            .and_then(|store| store.embedding_sweep_warning())
    }

    /// The edge kinds this build does not know that a read of this graph, or
    /// of a view it built, met since the last call, each returned once. Such
    /// an edge was skipped; a host logs each kind so the skip is seen.
    #[must_use]
    pub fn take_unknown_edge_kinds(&self) -> Vec<String> {
        self.unknown_edge_kinds.take_unreported()
    }

    /// The lock policy this graph's `work.db` was opened under, `None` when
    /// its storage was handed in whole.
    #[must_use]
    pub fn lock_policy(&self) -> Option<WriteContention> {
        self.lock
    }

    /// The same graph under `policy`: for a graph built over storage another
    /// graph opened, so it waits on the lock as that one does.
    #[must_use]
    pub fn with_lock_policy(mut self, policy: Option<WriteContention>) -> Self {
        self.lock = policy;
        self
    }

    /// A second handle on this graph's `work.db` whose store carries a vector
    /// index `dim` wide, created on first use. The index lives in the file,
    /// so every handle on it sees what this one writes.
    ///
    /// # Errors
    /// [`WorkError::VectorsNeedAFile`] for a graph opened from storage alone;
    /// a store already holding an index of another width, as storage refuses
    /// it; or as [`open_at`](Self::open_at).
    pub async fn with_vectors(
        &self,
        cascade: &Cascade,
        dim: NonZeroU32,
    ) -> Result<Self, WorkError> {
        let path = self.path.as_deref().ok_or(WorkError::VectorsNeedAFile)?;
        let storage = Arc::new(open_sqlite_at(path, cascade).await?);
        storage
            .configure_embedding_dim(dim)
            .map_err(StorageError::from)?;
        let lock = storage.write_contention();
        let mut graph = Self::from_storage(Arc::clone(&storage) as Arc<dyn Storage>).await?;
        graph.hylla_data.clone_from(&self.hylla_data);
        graph.path = Some(path.to_owned());
        graph.author_ids.clone_from(&self.author_ids);
        graph.lock = lock;
        graph.file = Some(storage);
        Ok(graph)
    }

    /// A second handle on this graph's `work.db` for searching the vector
    /// index it already holds, `dim` wide. Opening it writes nothing, so it
    /// never waits on another writer's lock: this graph made the schema when
    /// it opened the file, and making the index is
    /// [`with_vectors`](Self::with_vectors)'s.
    ///
    /// # Errors
    /// [`WorkError::VectorsNeedAFile`] for a graph opened from storage alone;
    /// [`WorkError::VectorIndexAbsent`] when the file holds no index;
    /// [`WorkError::VectorWidthMismatch`] when it holds one of another
    /// width; or as [`open_sqlite_at`].
    pub async fn reading_vectors(
        &self,
        cascade: &Cascade,
        dim: NonZeroU32,
    ) -> Result<Self, WorkError> {
        let path = self.path.as_deref().ok_or(WorkError::VectorsNeedAFile)?;
        let storage = Arc::new(open_sqlite_at(path, cascade).await?);
        self.over_held_index(storage, dim).await
    }

    /// This graph over `storage`, a fresh handle on the same file, carrying
    /// the index the file already holds at `dim`. The schema is not ensured
    /// again: that is a write, and this graph ensured it on open.
    async fn over_held_index(
        &self,
        storage: Arc<SqliteStorage>,
        dim: NonZeroU32,
    ) -> Result<Self, WorkError> {
        // Read, not written: this handle runs no schema open, yet its store
        // must know the format before its first board read or write. A Lean
        // file is refused before its vector index is looked at.
        let format = storage
            .load_board_format()
            .await
            .map_err(StorageError::from)?;
        if format == BoardFormat::Lean {
            return Err(lean_not_built("the board graph"));
        }
        let stored = storage
            .stored_vector_width()
            .await
            .map_err(StorageError::from)?
            .and_then(|w| u32::try_from(w).ok())
            .and_then(NonZeroU32::new)
            .ok_or(WorkError::VectorIndexAbsent)?;
        if stored != dim {
            return Err(WorkError::VectorWidthMismatch {
                index: stored,
                model: dim,
            });
        }
        storage
            .configure_embedding_dim(dim)
            .map_err(StorageError::from)?;
        Ok(Self {
            format,
            storage: Arc::clone(&storage) as Arc<dyn Storage>,
            artifact: self.artifact.clone(),
            scope: self.scope.clone(),
            hylla_data: self.hylla_data.clone(),
            path: self.path.clone(),
            author_ids: self.author_ids.clone(),
            lock: storage.write_contention(),
            file: Some(storage),
            #[cfg(test)]
            after_vector_scan: None,
            receipt_projection_failure: Arc::clone(&self.receipt_projection_failure),
            addressed_projection_failure: Arc::clone(&self.addressed_projection_failure),
            board: tokio::sync::Mutex::new(None),
            unknown_edge_kinds: Arc::clone(&self.unknown_edge_kinds),
        })
    }

    /// The same graph, writing each writer's id from `settings`: every node
    /// written from then on stores the id its writer's name means.
    #[must_use]
    pub fn with_author_ids(mut self, settings: hylla_settings::SettingsDb) -> Self {
        self.author_ids = Some(settings);
        self
    }

    /// `author` known by the id its name means now: through an alias, a
    /// bound session's id, else the id the name already writes under, else a
    /// new one kept from now on. Unchanged when it carries an id already, or
    /// this graph looks up no ids.
    ///
    /// # Errors
    /// [`WorkError::AuthorId`] when `settings.db` cannot be read or written.
    pub async fn identified(&self, author: Author) -> Result<Author, WorkError> {
        let Some(settings) = &self.author_ids else {
            return Ok(author);
        };
        if author.id.is_some() {
            return Ok(author);
        }
        let id = settings
            .board_author_id(author.as_str(), &Uuid::new_v4().to_string())
            .await
            .map_err(|source| WorkError::AuthorId {
                name: author.as_str().to_owned(),
                source: Box::new(source),
            })?;
        Ok(author.with_id(id))
    }

    /// `node` with its writer known by id, as [`identified`](Self::identified).
    async fn identify(&self, node: &mut WorkNode) -> Result<(), WorkError> {
        if self.author_ids.is_some() && node.author.id.is_none() {
            node.author = self.identified(node.author.clone()).await?;
        }
        Ok(())
    }

    /// Wraps any storage port and ensures its schema.
    ///
    /// # Errors
    /// Schema failure.
    pub async fn from_storage(storage: Arc<dyn Storage>) -> Result<Self, WorkError> {
        storage.ensure_schema().await?;
        // A store that reports no format is refused, never taken as Legacy:
        // a wrapper that drops it could otherwise send Legacy writes into a
        // Compact file.
        let format = storage
            .board_format()
            .ok_or(StorageError::BoardFormatUnreported)?;
        // The graph's reads and writes are not built for a Lean file yet, so
        // it refuses one here. The schema open above has already made the
        // Lean tables; no step after it runs.
        if format == BoardFormat::Lean {
            return Err(lean_not_built("the board graph"));
        }
        match storage.ensure_work_receipt_schema().await {
            Ok(()) | Err(StorageError::WorkReceiptProjectionUnsupported) => {}
            Err(error) => return Err(error.into()),
        }
        let artifact = ArtifactRef::new(WORK_ARTIFACT_ID, WORK_BRANCH)?;
        let scope = Scope::Artifact(artifact.clone());
        let graph = Self {
            format,
            storage,
            artifact,
            scope,
            hylla_data: None,
            path: None,
            author_ids: None,
            lock: None,
            file: None,
            #[cfg(test)]
            after_vector_scan: None,
            receipt_projection_failure: Arc::new(tokio::sync::Mutex::new(None)),
            addressed_projection_failure: Arc::new(tokio::sync::Mutex::new(None)),
            board: tokio::sync::Mutex::new(None),
            unknown_edge_kinds: Arc::default(),
        };
        match graph.format {
            BoardFormat::Legacy => graph.refresh_legacy_projections().await?,
            // Its receipt and route shapes (P7, P8) are made current here
            // when they land; a Compact file keeps no Legacy projection.
            BoardFormat::Compact => {}
            BoardFormat::Lean => return Err(lean_not_built("the board graph")),
        }
        Ok(graph)
    }

    /// Rebuilds the Legacy receipt and addressed projections when stale, as
    /// every Legacy open does. A corrupt source leaves the projection off and
    /// is reported, never fatal to the open.
    async fn refresh_legacy_projections(&self) -> Result<(), WorkError> {
        match self.refresh_receipt_projection().await {
            Ok(_) | Err(WorkError::Storage(StorageError::WorkReceiptProjectionUnsupported)) => {}
            Err(error @ WorkError::Corrupt { .. }) => {
                eprintln!("work receipt projection unavailable: {error}");
            }
            Err(error) => return Err(error),
        }
        match self.refresh_addressed_projection().await {
            Ok(_) | Err(WorkError::Storage(StorageError::WorkReceiptProjectionUnsupported)) => {}
            Err(error @ WorkError::Corrupt { .. }) => {
                eprintln!("work addressed projection unavailable: {error}")
            }
            Err(error) => return Err(error),
        }
        Ok(())
    }

    /// Validates stored receipt versions before publishing their derived routes.
    /// A concurrent graph write leaves the projection incomplete for a later retry.
    ///
    /// # Errors
    /// Corrupt receipt source or storage failure.
    pub async fn refresh_receipt_projection(&self) -> Result<bool, WorkError> {
        let mut failure = self.receipt_projection_failure.lock().await;
        let state = self
            .storage
            .work_receipt_projection_state(&self.scope)
            .await?;
        if state.ready {
            *failure = None;
            return Ok(true);
        }
        if let Some(cached) = failure.as_ref()
            && cached.generation == state.generation
        {
            return Err(WorkError::Corrupt {
                id: cached.id.clone(),
                reason: cached.reason.clone(),
            });
        }
        *failure = None;
        let mut receipt_edges = self.storage.edges(EdgeQuery {
            scope: Some(self.scope.clone()),
            kinds: vec!["receipt_of".into()],
            snapshot: Some(SnapshotPredicate::AtOrAfter(Snapshot::new(0))),
            ..Default::default()
        });
        let mut source_windows: std::collections::HashMap<NodeId, Vec<SnapshotWindow>> =
            std::collections::HashMap::new();
        while let Some(edge) = receipt_edges.try_next().await? {
            source_windows
                .entry(edge.from)
                .or_default()
                .push(edge.version);
        }
        let mut rows = self.storage.nodes(NodeQuery {
            scope: Some(self.scope.clone()),
            snapshot: Some(SnapshotPredicate::AtOrAfter(Snapshot::new(0))),
            ..NodeQuery::default()
        });
        let mut routes = Vec::new();
        let mut validated_windows: std::collections::HashMap<NodeId, Vec<SnapshotWindow>> =
            std::collections::HashMap::new();
        while let Some(row) = rows.try_next().await? {
            let carries_receipt = row
                .core
                .content
                .as_deref()
                .and_then(|content| serde_json::from_str::<serde_json::Value>(content).ok())
                .is_some_and(|payload| {
                    payload.get("receipt").is_some_and(|value| !value.is_null())
                });
            let is_receipt_source = source_windows.get(&row.core.id).is_some_and(|windows| {
                windows.iter().any(|window| {
                    window
                        .snapshot_end
                        .is_none_or(|end| row.version.snapshot_start < end)
                        && row
                            .version
                            .snapshot_end
                            .is_none_or(|end| window.snapshot_start < end)
                })
            });
            if row.core.kind != WorkNodeKind::Receipt.as_str() && !carries_receipt {
                if is_receipt_source {
                    let reason =
                        "a receipt_of edge starts at a node that is not a receipt".to_owned();
                    *failure = Some(ReceiptProjectionFailure {
                        generation: state.generation,
                        id: row.core.id.clone(),
                        reason: reason.clone(),
                    });
                    return Err(WorkError::Corrupt {
                        id: row.core.id,
                        reason,
                    });
                }
                continue;
            }
            let record = match decode(&row).and_then(|node| {
                node.receipt.ok_or_else(|| WorkError::Corrupt {
                    id: row.core.id.clone(),
                    reason: "receipt has no record".into(),
                })
            }) {
                Ok(record) => record,
                Err(WorkError::Corrupt { id, reason }) => {
                    *failure = Some(ReceiptProjectionFailure {
                        generation: state.generation,
                        id: id.clone(),
                        reason: reason.clone(),
                    });
                    return Err(WorkError::Corrupt { id, reason });
                }
                Err(error) => return Err(error),
            };
            if is_receipt_source {
                validated_windows
                    .entry(row.core.id.clone())
                    .or_default()
                    .push(row.version);
            }
            routes.push(hylla_storage::WorkReceiptRoute {
                node_id: row.core.id,
                snapshot_start: row.version.snapshot_start,
                recipient: record.to,
            });
        }
        for (id, edges) in source_windows {
            let mut windows = validated_windows.remove(&id).unwrap_or_default();
            windows.sort_unstable_by_key(|window| window.snapshot_start);
            for edge in edges {
                let mut covered_until = edge.snapshot_start;
                let mut covered = false;
                for window in &windows {
                    if window.snapshot_start > covered_until {
                        break;
                    }
                    match window.snapshot_end {
                        None => {
                            covered = true;
                            break;
                        }
                        Some(end) => {
                            covered_until = covered_until.max(end);
                            if edge.snapshot_end.is_some_and(|end| covered_until >= end) {
                                covered = true;
                                break;
                            }
                        }
                    }
                }
                if !covered {
                    let reason =
                        "receipt source does not cover the full receipt_of edge window".to_owned();
                    *failure = Some(ReceiptProjectionFailure {
                        generation: state.generation,
                        id: id.clone(),
                        reason: reason.clone(),
                    });
                    return Err(WorkError::Corrupt { id, reason });
                }
            }
        }
        self.storage
            .publish_work_receipt_routes(&self.scope, state.generation, &routes)
            .await
            .map_err(WorkError::from)
    }

    /// Reports routing readiness without repeating source validation.
    ///
    /// # Errors
    /// The cached source corruption or storage failure.
    pub async fn receipt_projection_status(&self) -> Result<bool, WorkError> {
        let addressed_failure = self.addressed_projection_failure.lock().await;
        let addressed = self
            .storage
            .work_addressed_projection_state(&self.scope)
            .await?;
        if !addressed.ready {
            if let Some(cached) = addressed_failure.as_ref()
                && cached.generation == addressed.generation
            {
                return Err(WorkError::Corrupt {
                    id: cached.id.clone(),
                    reason: cached.reason.clone(),
                });
            }
            return Ok(false);
        }
        drop(addressed_failure);
        let failure = self.receipt_projection_failure.lock().await;
        let state = self
            .storage
            .work_receipt_projection_state(&self.scope)
            .await?;
        if state.ready {
            return Ok(true);
        }
        if let Some(cached) = failure.as_ref()
            && cached.generation == state.generation
        {
            return Err(WorkError::Corrupt {
                id: cached.id.clone(),
                reason: cached.reason.clone(),
            });
        }
        Ok(false)
    }

    /// Validates complete item routing metadata before enabling indexed reads.
    ///
    /// # Errors
    /// Corrupt item payloads or storage failure.
    pub async fn refresh_addressed_projection(&self) -> Result<bool, WorkError> {
        let mut failure = self.addressed_projection_failure.lock().await;
        let state = self
            .storage
            .work_addressed_projection_state(&self.scope)
            .await?;
        if state.ready {
            *failure = None;
            return Ok(true);
        }
        if let Some(cached) = failure.as_ref()
            && cached.generation == state.generation
        {
            return Err(WorkError::Corrupt {
                id: cached.id.clone(),
                reason: cached.reason.clone(),
            });
        }
        *failure = None;
        let mut rows = self.storage.nodes(NodeQuery {
            scope: Some(self.scope.clone()),
            kinds: vec![
                "work.card".into(),
                "work.comment".into(),
                "work.question".into(),
                "work.answer".into(),
            ],
            snapshot: Some(SnapshotPredicate::AtOrAfter(Snapshot::new(0))),
            ..Default::default()
        });
        let mut routes = Vec::new();
        while let Some(row) = rows.try_next().await? {
            match addressed_route(&row) {
                Ok(route) => routes.push(route),
                Err(WorkError::Corrupt { id, reason }) => {
                    *failure = Some(ReceiptProjectionFailure {
                        generation: state.generation,
                        id: id.clone(),
                        reason: reason.clone(),
                    });
                    return Err(WorkError::Corrupt { id, reason });
                }
                Err(error) => return Err(error),
            }
        }
        self.storage
            .publish_work_addressed_routes(&self.scope, state.generation, &routes)
            .await
            .map_err(WorkError::from)
    }

    /// The underlying storage port.
    pub fn storage(&self) -> &Arc<dyn Storage> {
        &self.storage
    }

    /// Deterministic id for `(kind, key)`.
    ///
    /// # Errors
    /// [`WorkError::InvalidKey`], or [`WorkError::PaddedName`] — the key
    /// becomes the id's last segment, so `" p3 "` and `"p3"` would be two nodes
    /// reading as one.
    pub fn id_for(&self, kind: WorkNodeKind, key: &str) -> Result<NodeId, WorkError> {
        // `.` and `..` read as path steps, and a control character hides in
        // any rendering of the id.
        if key.trim().is_empty() || key.contains('/') {
            return Err(WorkError::InvalidKey {
                key: key.to_owned(),
            });
        }
        refuse_padded(key)?;
        if matches!(key, "." | "..") || key.chars().any(char::is_control) {
            return Err(WorkError::InvalidKey {
                key: key.to_owned(),
            });
        }
        Ok(NodeIdBuilder::new(&self.artifact)
            .segment(kind.segment())
            .segment(key)
            .build())
    }

    /// Creates a node with its outgoing edges in one guarded write.
    ///
    /// Of any number of racing creates of one id, through any handles on one
    /// file, exactly one succeeds, and it lands node and edges together or not
    /// at all.
    ///
    /// # Errors
    /// Invalid key, [`WorkError::AlreadyExists`], illegal edge pairing, or
    /// storage failure.
    pub async fn create(
        &self,
        new: NewWorkNode,
        links: &[(WorkEdgeKind, NodeId)],
    ) -> Result<WorkNode, WorkError> {
        self.create_marked(new, links, false, EntryMeta::default())
            .await
    }

    /// Writes a comment on `card` as an escalation, which puts the card back
    /// on top of the board.
    ///
    /// # Errors
    /// [`WorkError::WrongKind`] for any kind but a comment, refused before
    /// anything is written; otherwise as [`create`](Self::create).
    pub async fn escalate(&self, new: NewWorkNode, card: NodeId) -> Result<WorkNode, WorkError> {
        self.escalate_entry(new, card, EntryMeta::default()).await
    }

    /// [`create`](Self::create) for a thread entry that says what it is and
    /// whether it notifies.
    ///
    /// # Errors
    /// As [`create`](Self::create), plus [`WorkError::BadTag`] for a label a
    /// reader could not tell apart, and [`WorkError::EntryMetaNotTaken`] for a
    /// label or notify flag on a kind that takes none.
    pub async fn create_entry(
        &self,
        new: NewWorkNode,
        links: &[(WorkEdgeKind, NodeId)],
        meta: EntryMeta,
    ) -> Result<WorkNode, WorkError> {
        self.create_marked(new, links, false, meta).await
    }

    /// [`escalate`](Self::escalate) with what the entry says about itself.
    ///
    /// # Errors
    /// As [`escalate`](Self::escalate) and [`create_entry`](Self::create_entry).
    pub async fn escalate_entry(
        &self,
        new: NewWorkNode,
        card: NodeId,
        meta: EntryMeta,
    ) -> Result<WorkNode, WorkError> {
        if new.kind != WorkNodeKind::Comment {
            return Err(WorkError::WrongKind {
                id: self.id_for(new.kind, &new.key)?,
                expected: WorkNodeKind::Comment,
                found: new.kind,
            });
        }
        self.create_marked(new, &[(WorkEdgeKind::On, card)], true, meta)
            .await
    }

    async fn create_marked(
        &self,
        new: NewWorkNode,
        links: &[(WorkEdgeKind, NodeId)],
        escalated: bool,
        meta: EntryMeta,
    ) -> Result<WorkNode, WorkError> {
        if new.kind == WorkNodeKind::UserRead {
            return Err(WorkError::BadUserRead {
                reason: "a user-read action requires its typed record".to_owned(),
            });
        }
        let mut fresh = WorkNode::fresh(
            self.id_for(new.kind, &new.key)?,
            new.kind,
            new.author,
            new.body,
        );
        fresh.escalated = escalated;
        fresh.to = new.to;
        Self::mark_entry(&mut fresh, meta)?;
        self.insert(fresh, &new.key, links).await
    }

    /// Puts `meta` on the entry `node`, refusing what its kind cannot carry.
    fn mark_entry(node: &mut WorkNode, meta: EntryMeta) -> Result<(), WorkError> {
        checked_tag("label", meta.label.as_deref())?;
        if meta.label.is_some() && !node.kind.is_entry() {
            return Err(WorkError::EntryMetaNotTaken {
                kind: node.kind,
                field: "label",
            });
        }
        if meta.notify.is_some() && !node.kind.is_item() {
            return Err(WorkError::EntryMetaNotTaken {
                kind: node.kind,
                field: "notify",
            });
        }
        node.label = meta.label;
        node.notify = meta.notify;
        Ok(())
    }

    /// Creates a card tied to no run, in a declared column.
    ///
    /// # Errors
    /// [`WorkError::EmptyTitle`], [`WorkError::UndeclaredColumn`], or as
    /// [`create`](Self::create).
    pub async fn create_card(
        &self,
        new: NewCard,
        columns: &DeclaredColumns,
    ) -> Result<WorkNode, WorkError> {
        if new.title.trim().is_empty() {
            return Err(WorkError::EmptyTitle);
        }
        one_plain_line(&new.title)?;
        Ok(self
            .insert_card(
                new,
                columns,
                Vec::new(),
                &[],
                None,
                Vec::new(),
                None,
                ItemLinks::none(),
            )
            .await?
            .0)
    }

    /// [`create_card`](Self::create_card) landing with the column's node as
    /// `guard` read it, as a writer that read the column before a removal
    /// marked it would.
    #[cfg(test)]
    pub(crate) async fn create_card_read_at(
        &self,
        new: NewCard,
        columns: &DeclaredColumns,
        guard: ColumnGuard,
    ) -> Result<WorkNode, WorkError> {
        Ok(self
            .insert_card(
                new,
                columns,
                Vec::new(),
                &[],
                None,
                Vec::new(),
                Some(guard),
                ItemLinks::none(),
            )
            .await?
            .0)
    }

    /// [`create_card`](Self::create_card) with `files` attached to the card,
    /// all in ONE write, so a card is never seen without the files it was made
    /// with.
    ///
    /// # Errors
    /// As [`create_card`](Self::create_card) and [`attach`](Self::attach).
    pub async fn create_card_with_files(
        &self,
        new: NewCard,
        columns: &DeclaredColumns,
        files: Vec<AttachmentFile>,
    ) -> Result<(WorkNode, Vec<WorkNode>), WorkError> {
        self.create_card_with_links(new, columns, files, ItemLinks::none())
            .await
    }

    /// [`create_card_with_files`](Self::create_card_with_files) carrying
    /// `links`, in the same ONE write, as
    /// [`entry_with_links`](Self::entry_with_links) writes them. No one is
    /// on a card before it is made, so a new card tags no one.
    ///
    /// # Errors
    /// As [`create_card_with_files`](Self::create_card_with_files) and
    /// [`entry_with_links`](Self::entry_with_links).
    pub async fn create_card_with_links(
        &self,
        new: NewCard,
        columns: &DeclaredColumns,
        files: Vec<AttachmentFile>,
        links: ItemLinks,
    ) -> Result<(WorkNode, Vec<WorkNode>), WorkError> {
        if new.title.trim().is_empty() {
            return Err(WorkError::EmptyTitle);
        }
        one_plain_line(&new.title)?;
        self.insert_card(new, columns, Vec::new(), &[], None, files, None, links)
            .await
    }

    /// [`create_card`](Self::create_card) under declared size limits, with a
    /// non-empty body, pointing at corpus nodes (`refs`) and at work nodes
    /// (`related`, as `refers_to` edges), and under `parent` (a `child_of`
    /// edge), all in the same write.
    ///
    /// # Errors
    /// As [`create_card`](Self::create_card), plus [`WorkError::BadTitle`],
    /// [`WorkError::EmptyBody`], [`WorkError::TooLong`],
    /// [`WorkError::DuplicateRef`], [`WorkError::UnknownRef`], and for a
    /// `parent` that is not a board card [`WorkError::UnknownParent`],
    /// [`WorkError::WrongKind`] or [`WorkError::NotABoardCard`].
    pub async fn create_card_referencing(
        &self,
        new: NewCard,
        columns: &DeclaredColumns,
        limits: &WorkLimits,
        refs: Vec<CorpusRef>,
        related: &[NodeId],
        parent: Option<&NodeId>,
    ) -> Result<WorkNode, WorkError> {
        Ok(self
            .create_card_linking(
                new,
                columns,
                limits,
                refs,
                related,
                parent,
                ItemLinks::none(),
            )
            .await?
            .0)
    }

    /// [`create_card_referencing`](Self::create_card_referencing) carrying `links`, in the same
    /// ONE write, as [`entry_with_links`](Self::entry_with_links) writes them. Answers the card
    /// and the attachments its links add.
    ///
    /// # Errors
    /// As [`create_card_referencing`](Self::create_card_referencing) and
    /// [`create_card_with_links`](Self::create_card_with_links), plus [`LinkError::AlsoRelated`]
    /// for a target both linked and in `related`.
    #[allow(clippy::too_many_arguments)]
    pub async fn create_card_linking(
        &self,
        new: NewCard,
        columns: &DeclaredColumns,
        limits: &WorkLimits,
        refs: Vec<CorpusRef>,
        related: &[NodeId],
        parent: Option<&NodeId>,
        links: ItemLinks,
    ) -> Result<(WorkNode, Vec<WorkNode>), WorkError> {
        limits.check_title(&new.title)?;
        limits.check_body("body", &new.body)?;
        self.insert_card(new, columns, refs, related, parent, Vec::new(), None, links)
            .await
    }

    /// Creates the card `new` describes in one guarded write with its links,
    /// its files and its column's node, the node as `guard` read it or as
    /// read now. Another card landing in the column first makes the write
    /// read the node again; a removal marking it refuses the card.
    #[allow(clippy::too_many_arguments)]
    async fn insert_card(
        &self,
        new: NewCard,
        columns: &DeclaredColumns,
        refs: Vec<CorpusRef>,
        related: &[NodeId],
        parent: Option<&NodeId>,
        files: Vec<AttachmentFile>,
        guard: Option<ColumnGuard>,
        item_links: ItemLinks,
    ) -> Result<(WorkNode, Vec<WorkNode>), WorkError> {
        columns.admit(&new.column)?;
        refuse_duplicate_refs(&refs)?;
        let mut links = Vec::new();
        self.push_related(&mut links, related).await?;
        if let Some(parent) = parent {
            self.check_parent(parent).await?;
            links.push((WorkEdgeKind::ChildOf, parent.clone()));
        }
        let id = self.id_for(WorkNodeKind::Card, &new.key)?;
        let keys = Self::ordered_keys(files.len());
        let mut riders = files
            .into_iter()
            .zip(keys)
            .map(|(file, key)| self.attachment_rider(new.author.clone(), file, &id, key))
            .collect::<Result<Vec<_>, _>>()?;
        let resolved = self
            .resolve_links(&id, &new.author, None, &new.to, item_links)
            .await?;
        riders.extend(resolved.riders);
        for edge in resolved.edges {
            // A card's edit closes the edges its links opened; one shared with a related ref
            // could not be told apart, so it would close under the ref.
            if related.contains(&edge.1) {
                return Err(LinkError::AlsoRelated { id: edge.1 }.into());
            }
            links.push(edge);
        }
        let mut guard = match guard {
            Some(guard) => guard,
            None => self.column_guard(&new.column, columns).await?,
        };
        let author = new.author.clone();
        let mut fresh = WorkNode::fresh(id, WorkNodeKind::Card, new.author, new.body);
        fresh.title = Some(new.title);
        fresh.column = Some(new.column);
        fresh.refs = refs;
        fresh.to = new.to;
        fresh.links = resolved.links;
        let retry = WriteRetry::new(self.lock);
        loop {
            let landed = self
                .insert_with(
                    fresh.clone(),
                    &new.key,
                    &links,
                    riders.clone(),
                    Some((&guard, &author)),
                )
                .await;
            match landed {
                // Read again even when no retry is left, so a removal that
                // marked the column is the refusal, not the drift it caused.
                Err(drift @ WorkError::Drift { .. }) if drift_on(&drift, &guard) => {
                    guard = self.column_guard(&guard.column, columns).await?;
                    if !retry.again() {
                        return Err(drift);
                    }
                }
                other => return other,
            }
        }
    }

    /// The card `card` was created under, if any.
    ///
    /// # Errors
    /// Malformed edge row or storage failure.
    pub async fn parent_of(&self, card: &NodeId) -> Result<Option<NodeId>, WorkError> {
        Ok(self
            .edges_from(card)
            .await?
            .into_iter()
            .find(|e| e.kind == WorkEdgeKind::ChildOf)
            .map(|e| e.to))
    }

    /// Puts the board card `expected` under the board card `parent`, or under
    /// none, in ONE guarded write: the card's next version, the move of its
    /// `child_of` edge, the thread line `line` records it with, and the
    /// board's nesting node. Only the parent link changes; the card keeps its
    /// id, text, thread, column and sub-cards. `line`'s change and text are
    /// set here to what the write does, from the parent it finds; the text
    /// names no parent, which each reader names when it reads the line
    /// ([`WorkNode::words`]).
    ///
    /// Every re-parent lands with the nesting node's next version, so two
    /// re-parents that would together make a loop cannot both land: the
    /// later one reads the board again and is refused. Asking for the parent
    /// the card already has writes nothing.
    ///
    /// # Errors
    /// [`WorkError::Drift`] when `expected` is no longer current,
    /// [`WorkError::SelfParent`], [`WorkError::ParentLoop`], and for a
    /// `parent` that is not a board card [`WorkError::UnknownParent`],
    /// [`WorkError::WrongKind`] or [`WorkError::NotABoardCard`]; a malformed
    /// row or storage failure. A refusal writes nothing.
    pub async fn reparent_card(
        &self,
        expected: &WorkNode,
        parent: Option<&NodeId>,
        line: ChangeLine,
    ) -> Result<WorkNode, WorkError> {
        expect_kind(expected, WorkNodeKind::Card)?;
        if expected.column.is_none() {
            return Err(WorkError::NotABoardCard {
                id: expected.id.clone(),
            });
        }
        check_recipients(&line.to)?;
        if let Some(parent) = parent {
            if *parent == expected.id {
                return Err(WorkError::SelfParent {
                    card: expected.id.clone(),
                });
            }
            self.check_parent(parent).await?;
        }
        let retry = WriteRetry::new(self.lock);
        loop {
            // The nesting node is read before the board is walked, so any
            // re-parent landing after this read refuses the write below.
            let nesting = self.nesting_node(&line.author).await?;
            let now = self.current(expected).await?;
            let held: Vec<Edge> = self
                .open_edges(Some(&expected.id), None)
                .await?
                .into_iter()
                .filter(|e| e.relation_kind.as_deref() == Some(WorkEdgeKind::ChildOf.as_str()))
                .collect();
            if held.len() > 1 {
                return Err(WorkError::Corrupt {
                    id: expected.id.clone(),
                    reason: format!("card is under {} cards at once", held.len()),
                });
            }
            let from = held.first().map(|e| e.to.clone());
            if from.as_ref() == parent {
                return Ok(now);
            }
            if let Some(parent) = parent {
                self.refuse_loop(&expected.id, parent).await?;
            }
            // The text and the change come from the one parent this try found,
            // so the line never names a parent its change does not.
            let mut line = line.clone();
            line.author = self.identified(line.author).await?;
            line.change = BoardChange::Reparented {
                from,
                to: parent.cloned(),
            };
            line.body = line
                .change
                .reparent_words(|_| Ok::<_, WorkError>(UNNAMED_CARD.to_owned()))
                .unwrap_or_else(|| Ok(String::new()))?;
            let mut next = now.clone();
            next.author = line.author.clone();
            next.uuid = Uuid::new_v4();
            let mut nest_next = nesting.clone();
            nest_next.author = line.author.clone();
            nest_next.uuid = Uuid::new_v4();
            let moves = EdgeMoves {
                from: expected.id.clone(),
                kind: WorkEdgeKind::ChildOf,
                open: parent.into_iter().cloned().collect(),
                close: held,
            };
            let riders = vec![self.change_rider(&expected.id, line)?];
            let landed = self
                .land_revisions(
                    vec![(now, next.clone()), (nesting.clone(), nest_next)],
                    riders,
                    Some(&moves),
                    None,
                )
                .await;
            match landed {
                Ok(()) => return Ok(next),
                Err(WorkError::Drift { id, .. }) if id == nesting.id && retry.again() => {}
                Err(other) => return Err(other),
            }
        }
    }

    /// Refuses `parent` unless it is a board card: one that exists, is a
    /// card, and sits on a column.
    pub(crate) async fn check_parent(&self, parent: &NodeId) -> Result<(), WorkError> {
        let read = match self.storage.get_node(&self.scope, parent).await {
            Ok(row) => decode(&row)?,
            Err(StorageError::NodeNotFound { .. }) => {
                return Err(WorkError::UnknownParent { id: parent.clone() });
            }
            Err(other) => return Err(other.into()),
        };
        expect_kind(&read, WorkNodeKind::Card)?;
        // A run's card belongs to its run; parenting under one would give a
        // card two owners that disagree.
        if read.column.is_none() {
            return Err(WorkError::NotABoardCard { id: parent.clone() });
        }
        Ok(())
    }

    /// Refuses putting `card` under `parent` when `parent` is already under
    /// `card`, at any depth. A stored loop, which no write makes, ends the
    /// walk instead of running it forever.
    async fn refuse_loop(&self, card: &NodeId, parent: &NodeId) -> Result<(), WorkError> {
        let mut seen = BTreeSet::new();
        let mut at = Some(parent.clone());
        while let Some(id) = at {
            if id == *card {
                return Err(WorkError::ParentLoop);
            }
            if !seen.insert(id.clone()) {
                return Err(WorkError::Corrupt {
                    id,
                    reason: "the cards above it make a loop".to_owned(),
                });
            }
            at = self.parent_of(&id).await?;
        }
        Ok(())
    }

    /// The board's nesting node as it is now, made first when the board has
    /// none yet.
    async fn nesting_node(&self, author: &Author) -> Result<WorkNode, WorkError> {
        let id = self.id_for(WorkNodeKind::Nesting, NESTING_KEY)?;
        match self.storage.get_node(&self.scope, &id).await {
            Ok(row) => return decode(&row),
            Err(StorageError::NodeNotFound { .. }) => {}
            Err(other) => return Err(other.into()),
        }
        let fresh = WorkNode::fresh(
            id.clone(),
            WorkNodeKind::Nesting,
            author.clone(),
            NESTING_KEY.to_owned(),
        );
        match self.insert(fresh, NESTING_KEY, &[]).await {
            Ok(made) => Ok(made),
            // A rival made it between the read and the write: its row is the
            // one to land with.
            Err(made) => match self.storage.get_node(&self.scope, &id).await {
                Ok(row) => decode(&row),
                Err(_) => Err(made),
            },
        }
    }

    /// The caller-stable key `id` was created from.
    ///
    /// # Errors
    /// Missing node or storage failure.
    pub async fn key_of(&self, id: &NodeId) -> Result<String, WorkError> {
        Ok(self
            .storage
            .get_node(&self.scope, id)
            .await?
            .core
            .name
            .to_string())
    }

    /// Raises a titled question on the board card `card`, pointing at corpus
    /// nodes and at `related` work nodes in the same write.
    ///
    /// A run's card is refused: its questions are answered through the run's
    /// gate, so an answer written here would resume that gate with text meant
    /// for something else.
    ///
    /// # Errors
    /// [`WorkError::WrongKind`] when `card` is not a card,
    /// [`WorkError::NotABoardCard`] when it is a run's card,
    /// [`WorkError::EmptyTitle`], [`WorkError::BadTitle`],
    /// [`WorkError::EmptyBody`], [`WorkError::TooLong`],
    /// [`WorkError::DuplicateRef`], [`WorkError::UnknownRef`], or as
    /// [`create`](Self::create).
    pub async fn ask(
        &self,
        card: &NodeId,
        new: NewQuestion,
        limits: &WorkLimits,
        related: &[NodeId],
    ) -> Result<WorkNode, WorkError> {
        self.insert_question(card.clone(), Vec::new(), new, limits, related, None)
            .await
    }

    /// [`ask`](Self::ask) carrying `links`, in the same ONE write, as
    /// [`entry_with_links`](Self::entry_with_links) writes them: each linked
    /// file not already on the card is attached to the question, and each
    /// linked card or comment gets a `refers_to` edge. Every link is checked
    /// before anything is written.
    ///
    /// # Errors
    /// As [`ask`](Self::ask), plus every refusal of [`LinkError`] a link
    /// meets.
    pub async fn ask_with_links(
        &self,
        card: &NodeId,
        new: NewQuestion,
        limits: &WorkLimits,
        related: &[NodeId],
        links: ItemLinks,
    ) -> Result<WorkNode, WorkError> {
        self.insert_question_with_links(card.clone(), Vec::new(), new, limits, related, None, links)
            .await
    }

    /// Raises the question a board card asks about ITSELF: the card's title
    /// and text as the question's, hung on the card and `caused_by` it, so the
    /// card is answerable exactly as any question on it is. That text is the
    /// card's own, carried over, so `limits` never bound its length.
    ///
    /// Keyed by the card version that raised it, so a retry of one arrival is
    /// refused, not asked twice. `terminal` is as [`NewQuestion::terminal`].
    ///
    /// # Errors
    /// As [`card_question_text`] and [`ask`](Self::ask).
    pub async fn ask_about_card(
        &self,
        card: &WorkNode,
        author: Author,
        limits: &WorkLimits,
        terminal: Option<String>,
    ) -> Result<WorkNode, WorkError> {
        expect_kind(card, WorkNodeKind::Card)?;
        let limits = &limits.without_text_limits();
        let (title, body) = card_question_text(card.title.as_deref(), &card.body)?;
        let new = NewQuestion {
            key: format!("card-{}", card.uuid),
            author,
            title,
            body,
            refs: Vec::new(),
            to: Vec::new(),
            terminal,
        };
        let caused_by = vec![(WorkEdgeKind::CausedBy, card.id.clone())];
        self.insert_question(card.id.clone(), caused_by, new, limits, &[], None)
            .await
    }

    /// The unanswered question `card` raised about itself, if any: one hung on
    /// it and `caused_by` it, as [`ask_about_card`](Self::ask_about_card)
    /// writes. Lowest id first when, through a race, there are several.
    ///
    /// # Errors
    /// Malformed row or storage failure.
    pub async fn open_card_question(&self, card: &NodeId) -> Result<Option<NodeId>, WorkError> {
        for question in self.self_raised_questions(card).await? {
            if self.answer_of(&question).await?.is_none() {
                return Ok(Some(question));
            }
        }
        Ok(None)
    }

    /// The question `card` raised about itself, open or answered: the open
    /// one as [`open_card_question`](Self::open_card_question) reads it, else
    /// the answered one with the lowest id. `None` when the card never asked.
    ///
    /// # Errors
    /// Malformed row or storage failure.
    pub async fn raised_card_question(&self, card: &NodeId) -> Result<Option<NodeId>, WorkError> {
        let raised = self.self_raised_questions(card).await?;
        for question in &raised {
            if self.answer_of(question).await?.is_none() {
                return Ok(Some(question.clone()));
            }
        }
        Ok(raised.into_iter().next())
    }

    /// Every question hung on `card` and `caused_by` it, whatever its answer
    /// state, lowest id first.
    async fn self_raised_questions(&self, card: &NodeId) -> Result<Vec<NodeId>, WorkError> {
        let rows: Vec<Edge> = self
            .storage
            .edges(EdgeQuery {
                scope: Some(self.scope.clone()),
                to: Some(card.clone()),
                ..EdgeQuery::default()
            })
            .try_collect()
            .await?;
        let mut raised: Vec<NodeId> = rows
            .into_iter()
            .filter(|e| e.relation_kind.as_deref() == Some(WorkEdgeKind::CausedBy.as_str()))
            .map(|e| e.from)
            .collect();
        raised.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        let mut questions = Vec::new();
        for question in raised {
            if self.read_node(&question).await?.kind != WorkNodeKind::Question {
                continue;
            }
            let on_card = self
                .edges_from(&question)
                .await?
                .iter()
                .any(|e| e.kind == WorkEdgeKind::On && e.to == *card);
            if on_card {
                questions.push(question);
            }
        }
        Ok(questions)
    }

    /// Raises a question that replies to `question` rather than answering it:
    /// it hangs on the same card with a `caused_by` edge to `question`, which
    /// stays open. A question takes one answer, so a clarifying question is a
    /// question of its own, never a second answer.
    ///
    /// # Errors
    /// [`WorkError::WrongKind`] when `question` is not a question, a
    /// [`WorkError::Corrupt`] question hanging on no card, or as
    /// [`ask`](Self::ask).
    pub async fn follow_up(
        &self,
        question: &NodeId,
        new: NewQuestion,
        limits: &WorkLimits,
        related: &[NodeId],
    ) -> Result<WorkNode, WorkError> {
        self.follow_up_with_links(question, new, limits, related, ItemLinks::none())
            .await
    }

    /// [`follow_up`](Self::follow_up) carrying `links`, in the same ONE write, as
    /// [`ask_with_links`](Self::ask_with_links) writes them.
    ///
    /// # Errors
    /// As [`follow_up`](Self::follow_up) and [`ask_with_links`](Self::ask_with_links).
    pub async fn follow_up_with_links(
        &self,
        question: &NodeId,
        mut new: NewQuestion,
        limits: &WorkLimits,
        related: &[NodeId],
        links: ItemLinks,
    ) -> Result<WorkNode, WorkError> {
        let original = self.read_node(question).await?;
        expect_kind(&original, WorkNodeKind::Question)?;
        // A reply to a question is for whoever asked it.
        if new.to.is_empty() {
            new.to = vec![original.author.as_str().to_owned()];
        }
        let card = self
            .edges_from(question)
            .await?
            .into_iter()
            .find(|e| e.kind == WorkEdgeKind::On)
            .ok_or_else(|| WorkError::Corrupt {
                id: question.clone(),
                reason: "question hangs on no card".to_owned(),
            })?
            .to;
        let replies_to = vec![(WorkEdgeKind::CausedBy, question.clone())];
        self.insert_question_with_links(card, replies_to, new, limits, related, None, links)
            .await
    }

    pub(crate) async fn insert_question(
        &self,
        card: NodeId,
        caused_by: Vec<(WorkEdgeKind, NodeId)>,
        new: NewQuestion,
        limits: &WorkLimits,
        related: &[NodeId],
        approval: Option<SettingsApproval>,
    ) -> Result<WorkNode, WorkError> {
        self.insert_question_with_links(
            card,
            caused_by,
            new,
            limits,
            related,
            approval,
            ItemLinks::none(),
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn insert_question_with_links(
        &self,
        card: NodeId,
        caused_by: Vec<(WorkEdgeKind, NodeId)>,
        new: NewQuestion,
        limits: &WorkLimits,
        related: &[NodeId],
        approval: Option<SettingsApproval>,
        item_links: ItemLinks,
    ) -> Result<WorkNode, WorkError> {
        let on = self.read_node(&card).await?;
        expect_kind(&on, WorkNodeKind::Card)?;
        if on.column.is_none() {
            return Err(WorkError::NotABoardCard { id: card });
        }
        limits.check_title(&new.title)?;
        limits.check_body("body", &new.body)?;
        refuse_duplicate_refs(&new.refs)?;
        if let Some(name) = &new.terminal
            && let Some(reason) = hylla_config::terminal_identity_refusal(name)
        {
            return Err(WorkError::BadTerminal {
                name: name.clone(),
                reason,
            });
        }
        let id = self.id_for(WorkNodeKind::Question, &new.key)?;
        let resolved = self
            .resolve_links(&id, &new.author, Some(&card), &new.to, item_links)
            .await?;
        let mut links = vec![(WorkEdgeKind::On, card)];
        links.extend(caused_by);
        self.push_related(&mut links, related).await?;
        for edge in resolved.edges {
            if !links.contains(&edge) {
                links.push(edge);
            }
        }
        let mut fresh = WorkNode::fresh(id, WorkNodeKind::Question, new.author, new.body);
        fresh.title = Some(new.title);
        fresh.refs = new.refs;
        fresh.to = new.to;
        fresh.terminal = new.terminal;
        fresh.settings_approval = approval;
        fresh.links = resolved.links;
        // A question is asked to be answered: it always notifies whoever it
        // reaches.
        fresh.notify = Some(true);
        self.insert_with(fresh, &new.key, &links, resolved.riders, None)
            .await
            .map(|(question, _)| question)
    }

    /// Appends one `refers_to` link per `related` node, refusing a repeat or a
    /// node that does not exist by name.
    async fn push_related(
        &self,
        links: &mut Vec<(WorkEdgeKind, NodeId)>,
        related: &[NodeId],
    ) -> Result<(), WorkError> {
        self.check_related(related, &[]).await?;
        links.extend(
            related
                .iter()
                .map(|id| (WorkEdgeKind::RefersTo, id.clone())),
        );
        Ok(())
    }

    /// Refuses `related` work refs a write would refuse: a repeat, an id outside
    /// the work graph, or a node that does not exist. `pending` names nodes a
    /// caller will have written before the write that carries these refs, so a
    /// batch can be checked whole before any of it lands.
    ///
    /// # Errors
    /// [`WorkError::DuplicateRef`], [`WorkError::InvalidRef`],
    /// [`WorkError::UnknownRef`], or storage failure.
    pub async fn check_related(
        &self,
        related: &[NodeId],
        pending: &[NodeId],
    ) -> Result<(), WorkError> {
        self.check_related_unseen(related, pending, &BTreeSet::new())
            .await
    }

    /// [`check_related`](Self::check_related), with each id in `unseen` refused
    /// as one that does not exist, in its own turn: a caller comparing lists of
    /// ids cannot tell a row it may not see from no row at all.
    ///
    /// # Errors
    /// As [`check_related`](Self::check_related).
    pub async fn check_related_unseen(
        &self,
        related: &[NodeId],
        pending: &[NodeId],
        unseen: &BTreeSet<NodeId>,
    ) -> Result<(), WorkError> {
        for (i, id) in related.iter().enumerate() {
            if related[..i].contains(id) {
                return Err(WorkError::DuplicateRef {
                    what: id.to_string(),
                });
            }
            let root = format!("{}/", self.artifact);
            if !id.as_str().starts_with(&root) {
                return Err(WorkError::InvalidRef {
                    reason: format!("work ref {id} is not a work node id (under {root:?})"),
                });
            }
            if pending.contains(id) {
                continue;
            }
            if unseen.contains(id) {
                return Err(WorkError::UnknownRef { id: id.clone() });
            }
            match self.storage.get_node(&self.scope, id).await {
                Ok(_) => {}
                Err(StorageError::NodeNotFound { .. }) => {
                    return Err(WorkError::UnknownRef { id: id.clone() });
                }
                Err(other) => return Err(other.into()),
            }
        }
        Ok(())
    }

    /// Answers `question` directly. A question takes one answer: an answered
    /// question is refused and a stale version drifts.
    ///
    /// The answer's id is keyed by the QUESTION's key, not its version, so
    /// racing answers to any versions of one question claim one id and the
    /// storage gate lets exactly one land; the pre-checks only spare doomed
    /// writes. A question on a run's card is refused: its gate keys its answer
    /// by the gate, so two paths there would be two keys and two answers.
    ///
    /// # Errors
    /// [`WorkError::WrongKind`] when `question` is not a question,
    /// [`WorkError::NotABoardCard`] when it sits on a run's card,
    /// [`WorkError::Drift`], [`WorkError::AlreadyAnswered`], or as
    /// [`create`](Self::create).
    pub async fn answer(
        &self,
        question: &WorkNode,
        author: Author,
        body: impl Into<String>,
    ) -> Result<WorkNode, WorkError> {
        let asker = vec![question.author.as_str().to_owned()];
        self.answer_addressed(question, author, body, asker).await
    }

    /// [`answer`](Self::answer), for the people `to` names rather than the
    /// asker alone.
    ///
    /// # Errors
    /// As [`answer`](Self::answer), plus [`WorkError::BadRecipient`].
    pub async fn answer_addressed(
        &self,
        question: &WorkNode,
        author: Author,
        body: impl Into<String>,
        to: Vec<String>,
    ) -> Result<WorkNode, WorkError> {
        self.answer_with_links(question, author, body, to, ItemLinks::none())
            .await
    }

    /// [`answer_addressed`](Self::answer_addressed) carrying `links`, in the
    /// same ONE write, as [`entry_with_links`](Self::entry_with_links)
    /// writes them; a linked file not already on the card is attached to
    /// the answer.
    ///
    /// # Errors
    /// As [`answer_addressed`](Self::answer_addressed) and
    /// [`entry_with_links`](Self::entry_with_links).
    pub fn answer_with_links(
        &self,
        question: &WorkNode,
        author: Author,
        body: impl Into<String>,
        to: Vec<String>,
        links: ItemLinks,
    ) -> impl Future<Output = Result<WorkNode, WorkError>> {
        // Boxed and plain, as [`Self::change_card_read_at`] is: an answer's callers hold a
        // pointer rather than copies of the write's whole state.
        Box::pin(self.answer_settling(question, author, body.into(), to, None, None, links))
    }

    /// The one answer write. `decision` is the person's decision on a
    /// settings request, which only [`settings_request::decide`] passes; a
    /// written answer to a settings request is refused. With `settle`, the
    /// card the question is on goes to its column in the same write.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn answer_settling(
        &self,
        question: &WorkNode,
        author: Author,
        body: String,
        to: Vec<String>,
        decision: Option<SettingsApproval>,
        settle: Option<Settle<'_>>,
        links: ItemLinks,
    ) -> Result<WorkNode, WorkError> {
        expect_kind(question, WorkNodeKind::Question)?;
        let row = self.storage.get_node(&self.scope, &question.id).await?;
        let now = decode(&row)?;
        if now.uuid != question.uuid {
            return Err(WorkError::drift(question, Some(&now)));
        }
        let asks_settings = matches!(
            now.settings_approval,
            Some(SettingsApproval::Request { .. })
        );
        match (&decision, asks_settings) {
            (None, true) => {
                return Err(WorkError::DecisionOnly {
                    question: question.id.clone(),
                });
            }
            (Some(_), false) => {
                return Err(WorkError::NotASettingsRequest {
                    question: question.id.clone(),
                });
            }
            _ => {}
        }
        let mut on_card = None;
        let mut causes = Vec::new();
        for edge in self.edges_from(&question.id).await? {
            if edge.kind == WorkEdgeKind::CausedBy {
                causes.push(edge.to.clone());
            }
            if edge.kind == WorkEdgeKind::On {
                let card = self.read_node(&edge.to).await?;
                if card.column.is_none() {
                    return Err(WorkError::NotABoardCard { id: edge.to });
                }
                on_card = Some(card);
            }
        }
        if let Some(answer) = self.answer_of(&question.id).await? {
            return Err(WorkError::AlreadyAnswered {
                question: question.id.clone(),
                answer,
            });
        }
        let notify = Some(!to.is_empty());
        let key = row.core.name.to_string();
        // No caller chose this name, so its refusal is damage on the row.
        let id = self
            .id_for(WorkNodeKind::Answer, &key)
            .map_err(|error| WorkError::Corrupt {
                id: question.id.clone(),
                reason: format!("the stored name makes no answer id: {error}"),
            })?;
        let resolved = self
            .resolve_links(&id, &author, on_card.as_ref().map(|c| &c.id), &to, links)
            .await?;
        let mut fresh = WorkNode::fresh(id, WorkNodeKind::Answer, author, body);
        fresh.to = to;
        fresh.settings_approval = decision;
        fresh.links = resolved.links;
        if let Some(card) = on_card
            .as_mut()
            .filter(|card| causes.as_slice() == std::slice::from_ref(&card.id))
        {
            let (shown, words) = self.answered_words(&card.id).await?;
            fresh.question_words = Some(words);
            // A settling write is anchored on the version the words came from.
            *card = shown;
        }
        Self::mark_entry(
            &mut fresh,
            EntryMeta {
                label: None,
                notify,
            },
        )?;
        let mut edges = vec![(WorkEdgeKind::Answers, question.id.clone())];
        edges.extend(resolved.edges);
        if let (Some(settle), Some(card)) = (settle, on_card) {
            return self
                .answer_and_move(
                    question,
                    Rider {
                        node: fresh,
                        key,
                        links: edges,
                    },
                    resolved.riders,
                    card,
                    settle,
                )
                .await;
        }
        // This write has no guard on the card's version: a card edit that lands after the
        // HEAD recheck and before this write leaves the question with the words of a moment
        // earlier; the private mark still matches its words; card 3a0739d2-f5b0-46d5-957c-bde191c3b769.
        let created = self
            .insert_with(fresh, &key, &edges, resolved.riders, None)
            .await
            .map(|(answer, _)| answer);
        match created {
            Err(WorkError::AlreadyExists { id }) => Err(WorkError::AlreadyAnswered {
                question: question.id.clone(),
                answer: id,
            }),
            other => other,
        }
    }

    /// Lands `answer` to `question`, `card`'s body set to the outcome, and
    /// `card` moved to `settle`'s column in ONE write, with the thread line
    /// that records the move: the card leaves its place in the column it
    /// leaves, and enters the new one on top. A card already in that column
    /// stays where it is. The answer's id is claimed by the write, so of
    /// racing answers one lands.
    async fn answer_and_move(
        &self,
        question: &WorkNode,
        answer: Rider,
        files: Vec<Rider>,
        card: WorkNode,
        settle: Settle<'_>,
    ) -> Result<WorkNode, WorkError> {
        let Rider {
            node: answer,
            key,
            links: answer_links,
        } = answer;
        settle.columns.admit(settle.column)?;
        answer
            .author
            .enforce_link_text(
                self.author_ids.as_ref(),
                check_link_text(
                    None,
                    &answer.body,
                    answer.links.iter().map(|l| l.key.as_str()),
                ),
            )
            .await?;
        answer
            .author
            .enforce_link_text(
                self.author_ids.as_ref(),
                card.check_changed_text(&settle.body, &card.links),
            )
            .await?;
        let from = card
            .column
            .clone()
            .ok_or_else(|| WorkError::NotABoardCard {
                id: card.id.clone(),
            })?;
        let moving = from != settle.column;
        check_recipients(&answer.to)?;
        let mut answer = answer;
        answer.sent_at = Some(now_rfc3339().map_err(|reason| WorkError::Clock { reason })?);
        let author = self.identified(answer.author.clone()).await?;
        let mut revisions = Vec::new();
        let mut next = card.clone();
        next.author = author.clone();
        next.column = Some(settle.column.to_owned());
        next.body = settle.body;
        next.uuid = Uuid::new_v4();
        revisions.push((card.clone(), next));
        // Only the order of the column the card leaves changes, so only its row is read.
        let at = self.high_water().await?;
        let head = self
            .column_orders_head_at(std::slice::from_ref(&from), at)
            .await?;
        if moving
            && let Some(list) = head.order_node(&from)?
            && let Some(cards) = list.order.clone()
            && cards.contains(&card.id)
        {
            let write = OrderWrite {
                column: from.clone(),
                read: Some(list),
                cards: cards.into_iter().filter(|id| *id != card.id).collect(),
            };
            let read = self.order_node(&write, &author).await?;
            let mut moved = read.clone();
            moved.order = Some(write.cards);
            moved.author = author.clone();
            moved.uuid = Uuid::new_v4();
            revisions.push((read, moved));
        }
        let answer_id = answer.id.clone();
        // First, so the write's gate claims the answer's id.
        let mut riders = vec![Rider {
            node: answer,
            key,
            links: answer_links,
        }];
        riders.extend(files);
        if moving {
            // A decision can land on a card the person has taken into their own
            // columns, and these words outlive that column's privacy.
            let body = match (
                settle.private.contains(&from),
                settle.private.contains(settle.column),
            ) {
                (true, true) => PRIVATE_MOVE_WORDS.to_owned(),
                (true, false) => format!("{PRIVATE_SETTLE_WORDS} {}", settle.line),
                (false, _) => settle.line,
            };
            riders.push(self.change_rider(
                &card.id,
                ChangeLine {
                    author: author.clone(),
                    body,
                    change: BoardChange::Moved {
                        from,
                        to: settle.column.to_owned(),
                        position: None,
                        revealed: false,
                        concealed: false,
                    },
                    // The answer tells whoever asked; the line only records.
                    to: Vec::new(),
                },
            )?);
        }
        let landed = self
            .land_into(
                revisions,
                riders,
                None,
                moving.then_some(settle.column),
                settle.columns,
                &author,
                None,
            )
            .await;
        match landed {
            Ok(()) => self.read_node(&answer_id).await,
            Err(WorkError::Storage(StorageError::CasDrift {
                id: drifted,
                cause: CasDriftCause::AnchorDrift,
                ..
            })) if drifted == answer_id => Err(WorkError::AlreadyAnswered {
                question: question.id.clone(),
                answer: answer_id,
            }),
            Err(other) => Err(other),
        }
    }

    /// The words the question `card` raised about itself shows as its answer
    /// lands, with the card version they were read from. The words and their
    /// private mark are read at one pin, so the mark is always the one those
    /// very words carry and an agent never reads the person's words unmarked.
    /// The card must still be that version at HEAD after the read; one that
    /// changed meanwhile is read once more at a new pin, and one that changed
    /// again refuses as `WorkError::Drift`, as a settling answer's card
    /// does. Nothing here is silent: an answer that cannot keep its words
    /// does not land.
    ///
    /// # Errors
    /// `WorkError::Drift`, `WorkError::NotABoardCard`, `WorkError::EmptyTitle`,
    /// a malformed row or line, or storage failure.
    async fn answered_words(&self, card: &NodeId) -> Result<(WorkNode, AnsweredWords), WorkError> {
        let mut again = true;
        loop {
            let at = self.high_water().await?;
            let shown = decode(&self.storage.get_node_at(&self.scope, card, at).await?)?;
            let column = shown
                .column
                .clone()
                .ok_or_else(|| WorkError::NotABoardCard { id: card.clone() })?;
            let (title, body) = card_question_text(shown.title.as_deref(), &shown.body)?;
            let private =
                head::private_era_text_at(self.storage.as_ref(), &self.scope, card, at).await?;
            let now = self.read_node(card).await?;
            if now.uuid == shown.uuid {
                return Ok((
                    shown,
                    AnsweredWords {
                        title,
                        body,
                        column,
                        private,
                    },
                ));
            }
            if !std::mem::take(&mut again) {
                return Err(WorkError::drift(&shown, Some(&now)));
            }
        }
    }

    /// The id an answer to `question` has, written or not: it is keyed by the
    /// question's key, so it is known before the answer lands.
    ///
    /// # Errors
    /// No open row for `question`; a key [`id_for`](Self::id_for) refuses.
    pub async fn answer_id_of(&self, question: &NodeId) -> Result<NodeId, WorkError> {
        let row = self.storage.get_node(&self.scope, question).await?;
        self.id_for(WorkNodeKind::Answer, row.core.name.as_str())
    }

    /// The answer pointing at `question` at HEAD, from any writer.
    async fn answer_of(&self, question: &NodeId) -> Result<Option<NodeId>, WorkError> {
        let rows: Vec<Edge> = self
            .storage
            .edges(EdgeQuery {
                scope: Some(self.scope.clone()),
                to: Some(question.clone()),
                ..EdgeQuery::default()
            })
            .try_collect()
            .await?;
        Ok(rows
            .into_iter()
            .find(|e| e.relation_kind.as_deref() == Some(WorkEdgeKind::Answers.as_str()))
            .map(|e| e.from))
    }

    async fn insert(
        &self,
        fresh: WorkNode,
        key: &str,
        links: &[(WorkEdgeKind, NodeId)],
    ) -> Result<WorkNode, WorkError> {
        Ok(self
            .insert_with(fresh, key, links, Vec::new(), None)
            .await?
            .0)
    }

    /// Creates `fresh`, linked to nothing, only while every node in `under`
    /// is still open when the write runs: a node that hangs on another by
    /// what it records rather than by an edge is never created under one
    /// closed since it was read. A closed one refuses as not found.
    async fn insert_under(
        &self,
        fresh: WorkNode,
        key: &str,
        under: BTreeSet<NodeId>,
    ) -> Result<WorkNode, WorkError> {
        Ok(self
            .insert_guarded(fresh, key, &[], Vec::new(), None, under)
            .await?
            .0)
    }

    /// Creates `fresh` with its links and every rider with theirs, in one
    /// guarded write: all of them land, or none. With a `guard`, the write
    /// also lands the column node's next version by its author, anchored on
    /// the version the guard read, so it is refused once the column changed.
    async fn insert_with(
        &self,
        fresh: WorkNode,
        key: &str,
        links: &[(WorkEdgeKind, NodeId)],
        riders: Vec<Rider>,
        guard: Option<(&ColumnGuard, &Author)>,
    ) -> Result<(WorkNode, Vec<WorkNode>), WorkError> {
        self.insert_guarded(fresh, key, links, riders, guard, BTreeSet::new())
            .await
    }

    /// [`insert_with`](Self::insert_with), also requiring every node in
    /// `under` still open when the write runs. `under` rides only a plain
    /// create, with no rider and no guard.
    async fn insert_guarded(
        &self,
        mut fresh: WorkNode,
        key: &str,
        links: &[(WorkEdgeKind, NodeId)],
        mut riders: Vec<Rider>,
        guard: Option<(&ColumnGuard, &Author)>,
        under: BTreeSet<NodeId>,
    ) -> Result<(WorkNode, Vec<WorkNode>), WorkError> {
        if !under.is_empty() && (!riders.is_empty() || guard.is_some()) {
            return Err(WorkError::Corrupt {
                id: fresh.id.clone(),
                reason: "a create under open nodes takes no rider and no guard".to_owned(),
            });
        }
        match (&fresh.user_read, fresh.kind == WorkNodeKind::UserRead) {
            (Some(record), true) => record.check()?,
            (None, false) => {}
            _ => {
                return Err(WorkError::BadUserRead {
                    reason: "the typed record belongs only on a user-read node".to_owned(),
                });
            }
        }
        if !fresh.kind.takes_recipients() && !fresh.to.is_empty() {
            return Err(WorkError::RecipientsNotTaken { kind: fresh.kind });
        }
        check_recipients(&fresh.to)?;
        if fresh.kind.is_item() {
            fresh.sent_at = Some(now_rfc3339().map_err(|reason| WorkError::Clock { reason })?);
        }
        let id = fresh.id.clone();
        match self.storage.get_node(&self.scope, &id).await {
            Ok(_) => return Err(WorkError::AlreadyExists { id }),
            Err(StorageError::NodeNotFound { .. }) => {}
            Err(other) => return Err(other.into()),
        }
        // A link to a node this same write creates takes its kind from there:
        // no read can find it yet.
        let mut born: Vec<(NodeId, WorkNodeKind)> = vec![(id.clone(), fresh.kind)];
        let mut all_links: Vec<(WorkNodeKind, WorkEdgeKind, NodeId)> = links
            .iter()
            .map(|(edge, to)| (fresh.kind, *edge, to.clone()))
            .collect();
        for rider in &riders {
            born.push((rider.node.id.clone(), rider.node.kind));
            all_links.extend(
                rider
                    .links
                    .iter()
                    .map(|(edge, to)| (rider.node.kind, *edge, to.clone())),
            );
        }
        for (from, edge, target) in all_links {
            let to = match born.iter().find(|(id, _)| *id == target) {
                Some((_, kind)) => *kind,
                None => self.read_node(&target).await?.kind,
            };
            if !edge.admits(from, to) {
                return Err(WorkError::IllegalEdge { edge, from, to });
            }
        }

        // Only the board's own question repeats its card verbatim, without a second
        // copy of the card's targets. A follow-up is caused by another question.
        let question = fresh.kind == WorkNodeKind::Question;
        let mirror = question
            && fresh.title.is_some()
            && links.iter().any(|(kind, card)| {
                *kind == WorkEdgeKind::On && links.contains(&(WorkEdgeKind::CausedBy, card.clone()))
            });
        if carries_links(fresh.kind) && !mirror {
            fresh
                .author
                .enforce_link_text(
                    self.author_ids.as_ref(),
                    check_link_text(
                        fresh.title.as_deref().filter(|_| question),
                        &fresh.body,
                        fresh.links.iter().map(|l| l.key.as_str()),
                    ),
                )
                .await?;
        }
        // Each writer's id is looked up, and a new one kept, only once every
        // check above has passed, so a refused write leaves settings.db as it
        // was.
        self.identify(&mut fresh).await?;
        for rider in &mut riders {
            self.identify(&mut rider.node).await?;
        }
        // Every create of an item ends here, so this is where a Lean board
        // takes its own write: one write number, no column node and no
        // version row. A card's column was checked before it came here.
        if self.format == BoardFormat::Lean {
            return self.lean_insert(fresh, key, links, &riders, &under).await;
        }
        let guard = match guard {
            Some((guard, author)) => Some((guard, self.identified(author.clone()).await?)),
            None => None,
        };
        let guarded = guard.map(|(guard, author)| (guard, guard.next(&author)));
        let anchors: BTreeMap<NodeId, VeracityAnchor> = guarded
            .iter()
            .filter_map(|(guard, _)| guard.anchor())
            .collect();

        // Existence is decided by the storage gate inside the write transaction,
        // not by the read above: that read only spares a doomed write, and two
        // handles (or processes) on one work.db both pass it. Node and links ride
        // the same guarded write so a created node never stands without them.
        let (_, claimed) = self
            .land_forward(|at| {
                let window = SnapshotWindow::open(at);
                let mut nodes = vec![self.row(&fresh, key, window)?];
                let mut edges: Vec<Edge> = links
                    .iter()
                    .map(|(kind, to)| self.edge(&id, *kind, to, window))
                    .collect();
                for rider in &riders {
                    nodes.push(self.row(&rider.node, &rider.key, window)?);
                    edges.extend(
                        rider
                            .links
                            .iter()
                            .map(|(kind, to)| self.edge(&rider.node.id, *kind, to, window)),
                    );
                }
                if let Some((guard, next)) = &guarded {
                    nodes.push(self.guard_row(guard, next, window)?);
                }
                Ok((
                    ChangeSet {
                        scope: self.scope.clone(),
                        evict_file_paths: Vec::new(),
                        nodes,
                        edges,
                    },
                    CasExpectation {
                        node_id: id.clone(),
                        expected_snapshot_start: window.snapshot_start,
                        intent: if riders.is_empty() && guarded.is_none() {
                            CasIntent::InitializeContent {
                                expected: InitializeContentExpected::Missing,
                                requires_open: under.clone(),
                            }
                        } else {
                            CasIntent::CreateGroup {
                                anchors: anchors.clone(),
                                moves: BTreeMap::new(),
                            }
                        },
                    },
                ))
            })
            .await?;
        // The column's node moved, or a rival made it, after the guard read it.
        if let Err(StorageError::CasDrift {
            id: drifted,
            cause: CasDriftCause::AnchorDrift | CasDriftCause::TargetAbsent,
            ..
        }) = &claimed
            && let Some((guard, _)) = guarded.iter().find(|(guard, _)| guard.id == *drifted)
        {
            return Err(self.guard_lost(guard).await?);
        }
        match claimed {
            Ok(_) => {}
            // The gate found a row of this id, open or closed: a closed one is
            // a deleted node's key, which is never reopened.
            Err(StorageError::CasDrift {
                id: drifted,
                cause: CasDriftCause::AnchorDrift,
                ..
            }) if drifted == id => {
                return Err(WorkError::AlreadyExists { id });
            }
            // A link target closed after the read above, by a delete that won
            // the race; the same refusal that read gives for a missing node.
            Err(StorageError::CasDrift {
                id: drifted,
                cause: CasDriftCause::TargetAbsent,
                ..
            }) if under.contains(&drifted)
                || links
                    .iter()
                    .chain(riders.iter().flat_map(|r| r.links.iter()))
                    .any(|(_, target)| *target == drifted) =>
            {
                return Err(WorkError::Storage(StorageError::NodeNotFound {
                    scope: self.scope.clone(),
                    id: drifted,
                }));
            }
            Err(other) => return Err(other.into()),
        }

        Ok((fresh, riders.into_iter().map(|r| r.node).collect()))
    }

    fn row(&self, node: &WorkNode, key: &str, window: SnapshotWindow) -> Result<Node, WorkError> {
        Ok(Node {
            core: NodeCore {
                id: node.id.clone(),
                scope: self.scope.clone(),
                kind: node.kind.as_str().into(),
                name: key.to_owned().into(),
                locator: None,
                content: Some(encode(&node.id, &Payload::of(node))?),
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: window,
            enrichment: None,
            position: None,
        })
    }

    fn edge(&self, from: &NodeId, kind: WorkEdgeKind, to: &NodeId, window: SnapshotWindow) -> Edge {
        Edge {
            from: from.clone(),
            to: to.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some(kind.as_str().into()),
            scope: self.scope.clone(),
            algo_provenance: "human-curated".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: window,
        }
    }

    /// Reads one node at HEAD.
    ///
    /// # Errors
    /// Missing node, malformed row, or storage failure.
    pub async fn node(&self, id: &NodeId) -> Result<WorkNode, WorkError> {
        self.read_node(id).await
    }

    async fn read_node(&self, id: &NodeId) -> Result<WorkNode, WorkError> {
        decode(&self.storage.get_node(&self.scope, id).await?)
    }

    /// `id` at HEAD when it is still the version `version` a caller was shown;
    /// otherwise [`WorkError::Drift`] saying what changed since that version, or
    /// [`WorkError::UnknownVersion`] for text that was never a version of it.
    ///
    /// # Errors
    /// [`WorkError::Drift`], [`WorkError::UnknownVersion`], a missing node,
    /// malformed row or storage failure.
    pub async fn as_shown(&self, id: &NodeId, version: &str) -> Result<WorkNode, WorkError> {
        let now = self.read_node(id).await?;
        if now.uuid.to_string() == version {
            return Ok(now);
        }
        let shown = self
            .history(id)
            .await?
            .into_iter()
            .map(|v| v.node)
            .find(|node| node.uuid.to_string() == version);
        Err(match shown {
            Some(shown) => WorkError::drift(&shown, Some(&now)),
            None => WorkError::UnknownVersion {
                version: version.to_owned(),
            },
        })
    }

    /// The refusal of a write anchored on `read`, saying what another writer
    /// changed: the node is read again to see.
    ///
    /// # Errors
    /// A malformed row or storage failure on that read.
    async fn drifted(&self, read: &WorkNode) -> Result<WorkError, WorkError> {
        match self.read_node(&read.id).await {
            Ok(now) => Ok(WorkError::drift(read, Some(&now))),
            Err(WorkError::Storage(StorageError::NodeNotFound { .. })) => {
                Ok(WorkError::drift(read, None))
            }
            Err(other) => Err(other),
        }
    }

    /// Replaces `expected`'s author and body as ONE versioned write: the
    /// current window closes and a new one opens in the same transaction, so
    /// every prior version stays readable through [`history`](Self::history).
    ///
    /// Guarded by compare-and-swap on `expected`'s version: of any number of
    /// racing revisions from one version, through any handles on one file,
    /// exactly one lands; the rest get [`WorkError::Drift`] and write nothing.
    ///
    /// # Errors
    /// [`WorkError::Drift`], a missing node, a malformed row, or storage failure.
    pub async fn revise(
        &self,
        expected: &WorkNode,
        author: Author,
        body: impl Into<String>,
    ) -> Result<WorkNode, WorkError> {
        let body = body.into();
        self.advance(expected, &[], |next| {
            next.author = author;
            next.body = body;
        })
        .await
    }

    /// Moves a card to a declared column as one guarded versioned write, the
    /// same contract as [`revise`](Self::revise). A move to the column the card
    /// is already in writes nothing.
    ///
    /// # Errors
    /// [`WorkError::WrongKind`], [`WorkError::NotABoardCard`],
    /// [`WorkError::UndeclaredColumn`], or as [`revise`](Self::revise).
    pub async fn move_card(
        &self,
        expected: &WorkNode,
        author: Author,
        column: impl Into<String>,
        columns: &DeclaredColumns,
    ) -> Result<WorkNode, WorkError> {
        expect_kind(expected, WorkNodeKind::Card)?;
        if expected.column.is_none() {
            return Err(WorkError::NotABoardCard {
                id: expected.id.clone(),
            });
        }
        let column = column.into();
        columns.admit(&column)?;
        if expected.column.as_deref() == Some(column.as_str()) {
            return self.current(expected).await;
        }
        let author = self.identified(author).await?;
        let mut next = self.current(expected).await?;
        next.author = author.clone();
        next.column = Some(column.clone());
        next.uuid = Uuid::new_v4();
        self.land_into(
            vec![(expected.clone(), next.clone())],
            Vec::new(),
            None,
            Some(&column),
            columns,
            &author,
            None,
        )
        .await?;
        Ok(next)
    }

    /// Hides a board card from the default board read as one guarded versioned
    /// write, the same contract as [`move_card`](Self::move_card). Nothing is
    /// deleted: every version and everything hanging on the card stays
    /// readable. Archiving an archived card writes nothing.
    ///
    /// # Errors
    /// [`WorkError::WrongKind`], [`WorkError::NotABoardCard`], or as
    /// [`revise`](Self::revise).
    pub async fn archive_card(
        &self,
        expected: &WorkNode,
        author: Author,
    ) -> Result<WorkNode, WorkError> {
        self.set_archived(expected, author, true).await
    }

    /// Returns an archived card to the default board read; the inverse of
    /// [`archive_card`](Self::archive_card), with the same contract.
    ///
    /// # Errors
    /// As [`archive_card`](Self::archive_card).
    pub async fn unarchive_card(
        &self,
        expected: &WorkNode,
        author: Author,
    ) -> Result<WorkNode, WorkError> {
        self.set_archived(expected, author, false).await
    }

    async fn set_archived(
        &self,
        expected: &WorkNode,
        author: Author,
        archived: bool,
    ) -> Result<WorkNode, WorkError> {
        expect_kind(expected, WorkNodeKind::Card)?;
        // A run's card is the run's own projection; hiding it would hide a
        // step the run still reports.
        if expected.column.is_none() {
            return Err(WorkError::NotABoardCard {
                id: expected.id.clone(),
            });
        }
        if expected.archived == archived {
            return self.current(expected).await;
        }
        self.advance(expected, &[], |next| {
            next.author = author;
            next.archived = archived;
        })
        .await
    }

    /// Deletes a board card with its thread — comments, questions, their
    /// answers, outcomes — by closing every one of their windows and edges in
    /// ONE write. Closing is this store's delete: HEAD reads lose them, a read
    /// pinned before [`CardDeletion::closed_at`] still sees them, and a closed
    /// key is never reopened by a later create.
    ///
    /// Refused while any node outside the thread points into it, a child card
    /// included, so no open edge is left naming a closed node. The write itself
    /// re-checks that, so a comment, question or answer that lands between
    /// the read of the thread and the write refuses the delete as
    /// [`WorkError::Drift`] rather than being left open on a closed card.
    ///
    /// The card's duties stay open and are named in
    /// [`CardDeletion::assignments_left`]; [`crate::Board::delete_card`] ends them.
    /// Their [`WorkEdgeKind::DutyOf`] edges to the card do not refuse the delete:
    /// they close in the same write and count in [`CardDeletion::edges_closed`].
    ///
    /// # Errors
    /// [`WorkError::WrongKind`], [`WorkError::NotABoardCard`],
    /// [`WorkError::StillReferenced`], [`WorkError::Drift`], or storage failure.
    pub async fn delete_card(&self, expected: &WorkNode) -> Result<CardDeletion, WorkError> {
        self.retire_card(expected, None).await
    }

    /// [`delete_card`](Self::delete_card) for a caller that showed a person
    /// the thread first: `thread` is every thread node it showed, and a thread
    /// that leaves out an entry is refused as [`WorkError::Drift`], so nothing
    /// goes that the person never saw. A thread naming an entry not on the card,
    /// or empty while the card has entries, is refused as
    /// [`WorkError::ThreadNotAsRead`]. The card's board-change lines
    /// ([`WorkNode::is_board_change`]) are its history, shown to no one as its
    /// thread: they go with it, named in `thread` or not.
    ///
    /// # Errors
    /// [`WorkError::ThreadNotAsRead`], or as [`delete_card`](Self::delete_card).
    pub async fn delete_card_seen(
        &self,
        expected: &WorkNode,
        thread: &std::collections::BTreeSet<NodeId>,
    ) -> Result<CardDeletion, WorkError> {
        self.retire_card(expected, Some(thread)).await
    }

    async fn retire_card(
        &self,
        expected: &WorkNode,
        seen: Option<&std::collections::BTreeSet<NodeId>>,
    ) -> Result<CardDeletion, WorkError> {
        let plan = self.retire_read(expected, seen).await?;
        self.retire_land(expected, plan).await
    }

    /// Everything a delete of `expected` closes, as read now, each node
    /// anchored at the row read, so the write refuses what changed since.
    async fn retire_read(
        &self,
        expected: &WorkNode,
        seen: Option<&std::collections::BTreeSet<NodeId>>,
    ) -> Result<RetirePlan, WorkError> {
        expect_kind(expected, WorkNodeKind::Card)?;
        // A run's card is the run's own projection, like archive.
        if expected.column.is_none() {
            return Err(WorkError::NotABoardCard {
                id: expected.id.clone(),
            });
        }
        self.current(expected).await?;

        let mut doomed = vec![expected.id.clone()];
        let mut questions = Vec::new();
        // A board-change line is the card's history, which no reader is shown
        // as its thread: it goes with the card, and the thread compared below
        // leaves it out, whether or not the caller named it.
        let mut history = BTreeSet::new();
        for on in self.sources_into(&expected.id, WorkEdgeKind::On).await? {
            let node = self.read_node(&on).await?;
            if node.kind == WorkNodeKind::Question {
                doomed.extend(self.sources_into(&on, WorkEdgeKind::Answers).await?);
                questions.push(on.clone());
            }
            if node.is_board_change() {
                history.insert(on.clone());
            }
            doomed.push(on);
        }
        if let Some(seen) = seen {
            let thread: std::collections::BTreeSet<&NodeId> = doomed
                .iter()
                .filter(|id| **id != expected.id && !history.contains(*id))
                .collect();
            let seen: std::collections::BTreeSet<&NodeId> =
                seen.iter().filter(|id| !history.contains(*id)).collect();
            if thread != seen {
                // No writer takes one entry off a live card, so an entry given and
                // not here never was, and no other writer did anything. Named
                // limit: a comment landing after a true read of no entries looks
                // the same as a caller sending none, so it reads these words too.
                let not_as_read = seen.is_empty() || seen.iter().any(|id| !thread.contains(id));
                return Err(if not_as_read {
                    WorkError::ThreadNotAsRead
                } else {
                    thread_changed(expected)
                });
            }
        }
        // What hangs on an item belongs to it and has no life of its own, so it
        // goes with it. The person is shown the items, not these, so they stay
        // out of the thread compared above.
        let mut satellites = Vec::new();
        for id in &doomed {
            for kind in SATELLITE_EDGES {
                satellites.extend(self.sources_into(id, kind).await?);
            }
        }
        doomed.extend(satellites);
        // The person's unsent comment and answers are written for this card
        // alone and no edge ties them to it, so they are found by what they
        // are for. Anchored like the rest, a save over one of them that lands
        // meanwhile refuses the delete rather than being lost unseen; one
        // with no row must still have none when the delete's write runs.
        let mut absent = BTreeSet::new();
        for target in draft::drafts_on(&expected.id, questions) {
            let id = self.draft_id(&target)?;
            match self.storage.get_node(&self.scope, &id).await {
                Ok(_) => doomed.push(id),
                Err(StorageError::NodeNotFound { .. }) => {
                    absent.insert(id);
                }
                Err(other) => return Err(other.into()),
            }
        }
        let in_thread: std::collections::BTreeSet<&NodeId> = doomed.iter().collect();

        let mut edges = Vec::new();
        for id in &doomed {
            let into: Vec<Edge> = self.open_edges(None, Some(id)).await?;
            // A duty's edge to its own card belongs to the card: it closes with
            // the card. The duty itself stays open, for the board's delete to end.
            let (duties, into): (Vec<Edge>, Vec<Edge>) = into
                .into_iter()
                .partition(|e| *id == expected.id && assignment::is_duty_edge_to_its_card(e));
            edges.extend(duties);
            let outside: Vec<Edge> = into
                .into_iter()
                .filter(|e| !in_thread.contains(&e.from))
                .collect();
            // An edge that would have made its source part of the thread — a
            // comment or question on the card, an answer to one of its
            // questions, a file or receipt on any of them — landed after the
            // thread was read: the thread changed, nothing outside it holds the
            // card.
            let joined = |e: &Edge| match e.relation_kind.as_deref() {
                Some(kind) if kind == WorkEdgeKind::On.as_str() => e.to == expected.id,
                Some(kind) => {
                    kind == WorkEdgeKind::Answers.as_str()
                        || SATELLITE_EDGES.iter().any(|s| s.as_str() == kind)
                }
                None => false,
            };
            if outside.iter().any(joined) {
                return Err(thread_changed(expected));
            }
            // Every other edge from outside refuses, a kind this build does not
            // know included: skipping it would close the card and leave that
            // edge pointing at nothing.
            let mut by: Vec<NodeId> = outside.into_iter().map(|e| e.from).collect();
            if !by.is_empty() {
                by.sort();
                by.dedup();
                return Err(WorkError::StillReferenced {
                    node: id.clone(),
                    by,
                });
            }
            edges.extend(self.open_edges(Some(id), None).await?);
        }

        let mut rows = Vec::with_capacity(doomed.len());
        let mut anchors = BTreeMap::new();
        for id in &doomed {
            let row = self.storage.get_node(&self.scope, id).await?;
            // The card is anchored at the version the caller read, so a revise
            // that landed since drifts rather than being deleted unseen.
            if *id == expected.id {
                let now = decode(&row)?;
                if now.uuid != expected.uuid {
                    return Err(WorkError::drift(expected, Some(&now)));
                }
            }
            anchors.insert(
                id.clone(),
                RetireAnchor {
                    expected_snapshot_start: row.version.snapshot_start,
                    expected_content_hash: row.core.content_fingerprint(),
                },
            );
            rows.push(row);
        }
        let mut assignments = self.assignment_ids_on(&expected.id).await?;
        assignments.sort();
        Ok(RetirePlan {
            doomed,
            rows,
            anchors,
            edges,
            absent,
            assignments,
        })
    }

    /// Closes what `plan` read of `expected`'s delete, in one write.
    async fn retire_land(
        &self,
        expected: &WorkNode,
        plan: RetirePlan,
    ) -> Result<CardDeletion, WorkError> {
        let RetirePlan {
            doomed,
            rows,
            anchors,
            edges,
            absent,
            assignments,
        } = plan;
        let edges_closed = edges.len();

        // The thread was read outside the write, so the write re-checks it:
        // every node still as read, and no open edge left on any of them — a
        // comment or answer that landed since refuses the whole delete.
        let (closed_at, retired) = self
            .land_forward(|at| {
                let nodes = rows
                    .iter()
                    .map(|row| {
                        Ok(Node {
                            version: row.version.close(at)?,
                            ..row.clone()
                        })
                    })
                    .collect::<Result<Vec<_>, WorkError>>()?;
                let edges = edges
                    .iter()
                    .map(|e| {
                        Ok(Edge {
                            version: e.version.close(at)?,
                            ..e.clone()
                        })
                    })
                    .collect::<Result<Vec<_>, WorkError>>()?;
                Ok((
                    ChangeSet {
                        scope: self.scope.clone(),
                        evict_file_paths: Vec::new(),
                        nodes,
                        edges,
                    },
                    CasExpectation {
                        node_id: expected.id.clone(),
                        expected_snapshot_start: anchors[&expected.id].expected_snapshot_start,
                        intent: CasIntent::Retire {
                            anchors: anchors.clone(),
                            absent: absent.clone(),
                            creates: BTreeSet::new(),
                        },
                    },
                ))
            })
            .await?;
        match retired {
            Ok(_) => {}
            // A duty first written on the card between the read and this write
            // opened an edge into the card that this write does not close, so
            // the delete drifts on the card and its words say the card changed.
            // A rare edge, card
            // edge-a-duty-set-while-its-card-is-deleted-makes-the-delete-drift-2026-11-17.
            Err(StorageError::CasDrift {
                id: drifted,
                cause: CasDriftCause::AnchorDrift | CasDriftCause::TargetAbsent,
                ..
            }) => {
                return Err(if drifted == expected.id {
                    self.drifted(expected).await?
                } else {
                    thread_changed(expected)
                });
            }
            Err(other) => return Err(other.into()),
        }

        // Whoever deleted is told what closed, an agent included, so the
        // person's drafts stay out of it.
        let nodes = doomed
            .into_iter()
            .filter(|id| WorkNodeKind::of_id(id) != Some(WorkNodeKind::Draft))
            .collect();
        Ok(CardDeletion {
            card: expected.id.clone(),
            nodes,
            edges_closed,
            closed_at,
            assignments_left: assignments,
            duties_ended: Vec::new(),
        })
    }

    /// Sources of open `kind` edges into `to`, in id order.
    async fn sources_into(
        &self,
        to: &NodeId,
        kind: WorkEdgeKind,
    ) -> Result<Vec<NodeId>, WorkError> {
        let mut from: Vec<NodeId> = self
            .open_edges(None, Some(to))
            .await?
            .into_iter()
            .filter(|e| e.relation_kind.as_deref() == Some(kind.as_str()))
            .map(|e| e.from)
            .collect();
        from.sort();
        Ok(from)
    }

    /// Open edge rows from and/or to a node.
    async fn open_edges(
        &self,
        from: Option<&NodeId>,
        to: Option<&NodeId>,
    ) -> Result<Vec<Edge>, WorkError> {
        Ok(self
            .storage
            .edges(EdgeQuery {
                scope: Some(self.scope.clone()),
                from: from.cloned(),
                to: to.cloned(),
                ..EdgeQuery::default()
            })
            .try_collect()
            .await?)
    }

    /// Puts a card's work on `branch`: the card's new version, its `on_branch`
    /// edge, and the branch node itself on first use all ride ONE guarded
    /// write, so of several writers racing one card version to different
    /// branches the losers leave no row behind. Linking the branch a card is
    /// already on writes nothing.
    ///
    /// # Errors
    /// [`WorkError::WrongKind`], [`WorkError::EmptyBranch`],
    /// [`WorkError::PaddedName`], [`WorkError::BranchConflict`], or as
    /// [`revise`](Self::revise).
    pub async fn link_branch(
        &self,
        expected: &WorkNode,
        author: Author,
        branch: impl Into<String>,
    ) -> Result<WorkNode, WorkError> {
        expect_kind(expected, WorkNodeKind::Card)?;
        let branch = branch.into();
        if branch.trim().is_empty() {
            return Err(WorkError::EmptyBranch);
        }
        refuse_padded(&branch)?;
        match expected.branch.as_deref() {
            Some(linked) if linked == branch => return self.current(expected).await,
            Some(linked) => {
                return Err(WorkError::BranchConflict {
                    card: expected.id.clone(),
                    linked: linked.to_owned(),
                    requested: branch,
                });
            }
            None => {}
        }
        let key = branch_key(&branch);
        let branch_id = self.id_for(WorkNodeKind::Branch, &key)?;
        let links = [(WorkEdgeKind::OnBranch, branch_id.clone())];
        let mint = match self.storage.get_node(&self.scope, &branch_id).await {
            Ok(_) => None,
            Err(StorageError::NodeNotFound { .. }) => Some(Mint {
                node: WorkNode::fresh(
                    branch_id.clone(),
                    WorkNodeKind::Branch,
                    author.clone(),
                    branch.clone(),
                ),
                key,
            }),
            Err(other) => return Err(other.into()),
        };
        let minted = mint.is_some();
        let onto = |author: Author, branch: String| {
            move |next: &mut WorkNode| {
                next.author = author;
                next.branch = Some(branch);
            }
        };
        let linked = self
            .advance_minting(expected, mint, &links, onto(author.clone(), branch.clone()))
            .await;
        match linked {
            // Our mint met a rival's committed row for the same branch, minted
            // between our read and our write. That row is durable now, so the
            // retry reads it and carries no mint of its own.
            Err(WorkError::Storage(_))
                if minted && self.storage.get_node(&self.scope, &branch_id).await.is_ok() =>
            {
                self.advance_minting(expected, None, &links, onto(author, branch))
                    .await
            }
            other => other,
        }
    }

    /// The committed snapshot a new write aims at: one band past everything
    /// already recorded, closes included. Only an aim: it is read before the
    /// write, so [`land_forward`](Self::land_forward) is what holds it.
    async fn next_snapshot(&self) -> Result<Snapshot, WorkError> {
        let high = self.storage.high_water(&self.scope).await?;
        Ok(Snapshot::committed(high.value() / Snapshot::SCALE + 1)?)
    }

    /// Lands the guarded write `build` makes for a snapshot, so no write lands
    /// in a past some read may already have pinned.
    ///
    /// Another handle on the same work.db can commit between reading the
    /// high-water mark and taking the write lock. The write transaction reads
    /// the mark again and refuses a landing at or below it, and the write is
    /// rebuilt one band above the new mark, for as long as the declared lock
    /// policy lets one write wait ([`WriteRetry`]); then the last refusal is
    /// returned rather than spinning. A graph with no declared policy rebuilds
    /// nothing: its first refusal is the outcome, a typed
    /// [`CasDriftCause::StaleSnapshot`] drift.
    ///
    /// Returns the snapshot of the last attempt and its outcome; the outcome's
    /// errors are the caller's to classify.
    ///
    /// # Errors
    /// Whatever `build` or the high-water read raises.
    async fn land_forward(
        &self,
        build: impl Fn(Snapshot) -> Result<(ChangeSet, CasExpectation), WorkError>,
    ) -> Result<(Snapshot, Result<ApplyReport, StorageError>), WorkError> {
        let retry = WriteRetry::new(self.lock);
        loop {
            let mut at = self.next_snapshot().await?;
            let (mut changes, mut expect) = build(at)?;
            // A row the write advances must land past the version it was read
            // at; a mark read before that row would aim too low.
            let advanced = match &expect.intent {
                CasIntent::VeracityWrite { anchors } | CasIntent::CreateGroup { anchors, .. } => {
                    anchors.values().map(|a| a.expected_snapshot_start).max()
                }
                _ => None,
            };
            if let Some(read_at) = advanced
                && read_at >= at
            {
                at = Snapshot::committed(read_at.value() / Snapshot::SCALE + 1)?;
                (changes, expect) = build(at)?;
            }
            let receipt_batch = !changes.nodes.is_empty()
                && changes
                    .nodes
                    .iter()
                    .all(|node| node.core.kind == WorkNodeKind::Receipt.as_str());
            let landed = if receipt_batch {
                let routes = changes
                    .nodes
                    .iter()
                    .map(|row| {
                        let node = decode(row)?;
                        let record = node.receipt.ok_or_else(|| WorkError::Corrupt {
                            id: row.core.id.clone(),
                            reason: "receipt has no record".into(),
                        })?;
                        Ok(hylla_storage::WorkReceiptRoute {
                            node_id: row.core.id.clone(),
                            snapshot_start: row.version.snapshot_start,
                            recipient: record.to,
                        })
                    })
                    .collect::<Result<Vec<_>, WorkError>>()?;
                match self
                    .storage
                    .apply_work_receipts_forward(changes.clone(), expect.clone(), &routes)
                    .await
                {
                    Err(StorageError::WorkReceiptProjectionUnsupported) => {
                        self.storage.apply_cas_forward(changes, expect).await
                    }
                    result => result,
                }
            } else {
                let routes = changes
                    .nodes
                    .iter()
                    .filter(|row| {
                        matches!(
                            row.core.kind.as_str(),
                            "work.card" | "work.comment" | "work.question" | "work.answer"
                        )
                    })
                    .map(addressed_route)
                    .collect::<Result<Vec<_>, _>>()?;
                match self
                    .storage
                    .apply_work_addressed_forward(changes.clone(), expect.clone(), &routes)
                    .await
                {
                    Err(StorageError::WorkReceiptProjectionUnsupported) => {
                        self.storage.apply_cas_forward(changes, expect).await
                    }
                    result => result,
                }
            };
            match landed {
                Err(StorageError::CasDrift {
                    cause: CasDriftCause::StaleSnapshot,
                    ..
                }) if retry.again() => {}
                landed => return Ok((at, landed)),
            }
        }
    }

    /// `expected` re-read, refused as drift if it is no longer current.
    async fn current(&self, expected: &WorkNode) -> Result<WorkNode, WorkError> {
        let read = self.read_node(&expected.id).await?;
        if read.uuid != expected.uuid {
            return Err(WorkError::drift(expected, Some(&read)));
        }
        Ok(read)
    }

    /// Closes `expected`'s window and opens the version `change` makes of it,
    /// with `links` from it, in one compare-and-swap write.
    async fn advance(
        &self,
        expected: &WorkNode,
        links: &[(WorkEdgeKind, NodeId)],
        change: impl FnOnce(&mut WorkNode),
    ) -> Result<WorkNode, WorkError> {
        self.advance_minting(expected, None, links, change).await
    }

    /// [`advance`](Self::advance), additionally creating `mint` in the same
    /// transaction. A link may target it before it exists: its kind comes from
    /// the mint rather than a read.
    async fn advance_minting(
        &self,
        expected: &WorkNode,
        mint: Option<Mint>,
        links: &[(WorkEdgeKind, NodeId)],
        change: impl FnOnce(&mut WorkNode),
    ) -> Result<WorkNode, WorkError> {
        let id = &expected.id;
        let current = self.storage.get_node(&self.scope, id).await?;
        let read = decode(&current)?;
        if read.kind == WorkNodeKind::UserRead {
            return Err(WorkError::BadUserRead {
                reason: "a user-read action is immutable".to_owned(),
            });
        }
        if read.uuid != expected.uuid {
            return Err(WorkError::drift(expected, Some(&read)));
        }
        for (edge, target) in links {
            let to = match &mint {
                Some(m) if m.node.id == *target => m.node.kind,
                _ => self.read_node(target).await?.kind,
            };
            if !edge.admits(read.kind, to) {
                return Err(WorkError::IllegalEdge {
                    edge: *edge,
                    from: read.kind,
                    to,
                });
            }
        }

        let mut updated = read.clone();
        change(&mut updated);
        updated
            .author
            .enforce_link_text(
                self.author_ids.as_ref(),
                read.check_changed_text(&updated.body, &updated.links),
            )
            .await?;
        updated.uuid = Uuid::new_v4();
        self.identify(&mut updated).await?;
        let mut mint = mint;
        if let Some(m) = &mut mint {
            self.identify(&mut m.node).await?;
        }
        let content = encode(id, &Payload::of(&updated))?;

        // The one guarded intent whose gate is snapshot_start AND content
        // fingerprint with a mandatory advance: a work row has no locator for a
        // region anchor, and each version's content carries its own uuid, so the
        // fingerprint pins the exact version the caller read.
        let anchor = VeracityAnchor {
            expected_snapshot_start: current.version.snapshot_start,
            expected_content_hash: current.core.content_fingerprint(),
        };
        let (_, landed) = self
            .land_forward(|at| {
                let window = SnapshotWindow::open(at);
                let mut next = current.clone();
                next.version = window;
                next.core.content = Some(content.clone());
                // Deviates from the storage G7 caller obligation on purpose: the
                // edges are this node's own new version, but a mint the anchor map
                // cannot name rides the unguarded graft path, so one landing above
                // a rival's committed row closes and reopens it. Safe — the
                // re-mint carries the same id, kind and body, windows stay
                // contiguous with one open, and a loser's batch lands nothing.
                let edges = links
                    .iter()
                    .map(|(kind, to)| self.edge(id, *kind, to, window))
                    .collect();
                let mut nodes = vec![next];
                if let Some(m) = &mint {
                    nodes.push(self.row(&m.node, &m.key, window)?);
                }
                Ok((
                    ChangeSet {
                        scope: self.scope.clone(),
                        evict_file_paths: Vec::new(),
                        nodes,
                        edges,
                    },
                    CasExpectation {
                        node_id: id.clone(),
                        expected_snapshot_start: current.version.snapshot_start,
                        intent: CasIntent::VeracityWrite {
                            anchors: BTreeMap::from([(id.clone(), anchor.clone())]),
                        },
                    },
                ))
            })
            .await?;
        match landed {
            Ok(_) => {}
            // Only a lost race is Drift: a moved or vanished row. A malformed
            // write is our own bug and surfaces as itself.
            Err(StorageError::CasDrift {
                id: drifted,
                cause: CasDriftCause::AnchorDrift | CasDriftCause::TargetAbsent,
                ..
            }) if drifted == *id => {
                return Err(self.drifted(expected).await?);
            }
            Err(other) => return Err(other.into()),
        }

        Ok(updated)
    }

    /// The order node of `column`, if the person ever put its cards in order.
    ///
    /// # Errors
    /// Malformed row or storage failure.
    pub async fn column_order(&self, column: &str) -> Result<Option<WorkNode>, WorkError> {
        let id = self.id_for(WorkNodeKind::Order, &order_key(column))?;
        match self.storage.get_node(&self.scope, &id).await {
            Ok(row) => Ok(Some(decode(&row)?)),
            Err(StorageError::NodeNotFound { .. }) => Ok(None),
            Err(other) => Err(other.into()),
        }
    }

    /// `column`'s own node as it is now, the one every card written into the
    /// column lands with. Refused while a removal is taking away the
    /// declaration `columns` read the column from, or any declaration of it
    /// when `columns` names none.
    ///
    /// # Errors
    /// [`WorkError::ColumnGoing`], a malformed row or storage failure.
    pub(crate) async fn column_guard(
        &self,
        column: &str,
        columns: &DeclaredColumns,
    ) -> Result<ColumnGuard, WorkError> {
        let guard = self.read_column_guard(column).await?;
        if let Some((node, _)) = &guard.read
            && let Some(going) = &node.removing
            && columns
                .declaration(column)
                .is_none_or(|declared| declared == going)
        {
            return Err(WorkError::ColumnGoing {
                column: column.to_owned(),
            });
        }
        Ok(guard)
    }

    async fn read_column_guard(&self, column: &str) -> Result<ColumnGuard, WorkError> {
        let key = order_key(column);
        let id = self.id_for(WorkNodeKind::Column, &key)?;
        let read = match self.storage.get_node(&self.scope, &id).await {
            Ok(row) => Some((decode(&row)?, row)),
            Err(StorageError::NodeNotFound { .. }) => None,
            Err(other) => return Err(other.into()),
        };
        Ok(ColumnGuard {
            column: column.to_owned(),
            id,
            key,
            read,
        })
    }

    /// The refusal of a write that lost the race for `guard`'s node: another
    /// card landed in the column first, or a removal marked it.
    async fn guard_lost(&self, guard: &ColumnGuard) -> Result<WorkError, WorkError> {
        let now = self.read_column_guard(&guard.column).await?;
        let now = now.read.map(|(node, _)| node);
        Ok(match &guard.read {
            Some((read, _)) => WorkError::drift(read, now.as_ref()),
            None => WorkError::Drift {
                id: guard.id.clone(),
                expected: Uuid::nil(),
                what: match now {
                    Some(now) if now.removing.is_some() => {
                        format!("the column {} is being removed", guard.column)
                    }
                    _ => by_another(&format!("put a card in the column {}", guard.column)),
                },
            },
        })
    }

    /// `guard`'s node row in a write landing at `window`: its next version
    /// over the row it was read at, or a new row when it had none.
    fn guard_row(
        &self,
        guard: &ColumnGuard,
        next: &WorkNode,
        window: SnapshotWindow,
    ) -> Result<Node, WorkError> {
        match &guard.read {
            Some((_, row)) => {
                let mut row = row.clone();
                row.version = window;
                row.core.content = Some(encode(&guard.id, &Payload::of(next))?);
                Ok(row)
            }
            None => self.row(next, &guard.key, window),
        }
    }

    /// Marks `column`'s node as taken by a removal of its declaration
    /// `declared` (its row id in `settings.db`): from this write on, every
    /// card write into the column under that declaration is refused. A card
    /// written into the column meanwhile makes the mark read the node again.
    /// Returns the node as marked, which
    /// [`unmark_column_removal`](Self::unmark_column_removal) takes to undo it.
    ///
    /// # Errors
    /// [`WorkError::Drift`] when card writes kept landing in the column, a
    /// malformed row or storage failure.
    pub async fn mark_column_removal(
        &self,
        column: &str,
        declared: &str,
        author: &Author,
    ) -> Result<WorkNode, WorkError> {
        let retry = WriteRetry::new(self.lock);
        loop {
            let guard = self.read_column_guard(column).await?;
            let marked = match &guard.read {
                Some((node, _)) => {
                    let declared = declared.to_owned();
                    let author = author.clone();
                    self.advance(node, &[], move |next| {
                        next.author = author;
                        next.removing = Some(declared);
                    })
                    .await
                }
                None => {
                    let mut fresh = guard.next(author);
                    fresh.removing = Some(declared.to_owned());
                    match self.insert(fresh, &guard.key, &[]).await {
                        Err(WorkError::AlreadyExists { .. }) => {
                            Err(self.guard_lost(&guard).await?)
                        }
                        other => other,
                    }
                }
            };
            match marked {
                Err(WorkError::Drift { .. }) if retry.again() => {}
                other => return other,
            }
        }
    }

    /// Takes the mark [`mark_column_removal`](Self::mark_column_removal) put
    /// on a column's node off again, when the removal did not go ahead.
    ///
    /// # Errors
    /// [`WorkError::Drift`] when the node changed since it was marked, a
    /// malformed row or storage failure.
    pub async fn unmark_column_removal(
        &self,
        marked: &WorkNode,
        author: &Author,
    ) -> Result<WorkNode, WorkError> {
        expect_kind(marked, WorkNodeKind::Column)?;
        let author = author.clone();
        self.advance(marked, &[], move |next| {
            next.author = author;
            next.removing = None;
        })
        .await
    }

    /// The order node of `column` as the writer read it, so the revision is
    /// anchored on what its new list was made from. A column with no order
    /// when it was read gets an empty one now; one a rival made since then
    /// is drift, since the new list was made without it.
    async fn order_node(&self, write: &OrderWrite, author: &Author) -> Result<WorkNode, WorkError> {
        if let Some(read) = &write.read {
            expect_kind(read, WorkNodeKind::Order)?;
            return Ok(read.clone());
        }
        let key = order_key(&write.column);
        let mut fresh = WorkNode::fresh(
            self.id_for(WorkNodeKind::Order, &key)?,
            WorkNodeKind::Order,
            author.clone(),
            write.column.clone(),
        );
        fresh.order = Some(Vec::new());
        match self.insert(fresh, &key, &[]).await {
            Ok(node) => Ok(node),
            Err(WorkError::AlreadyExists { id }) => Err(WorkError::Drift {
                expected: self.read_node(&id).await?.uuid,
                id,
                what: by_another(&format!("put the column {} in order", write.column)),
            }),
            Err(other) => Err(other),
        }
    }

    /// Writes one board change as ONE guarded write: `change` on the card
    /// (when it changes anything), each column's new order, and the thread
    /// line that records the change, with who made it and when. A card or an
    /// order another writer changed since it was read refuses the whole write
    /// as [`WorkError::Drift`], and nothing lands.
    ///
    /// Columns are checked against `columns`; which ones exist, and what the
    /// line says, are the caller's.
    ///
    /// # Errors
    /// [`WorkError::WrongKind`], [`WorkError::NotABoardCard`],
    /// [`WorkError::UndeclaredColumn`], [`WorkError::EmptyTitle`] or
    /// [`WorkError::BadTitle`] for a new title, [`WorkError::BadTag`],
    /// [`WorkError::BadRecipient`], [`WorkError::Drift`], or storage failure.
    pub fn change_card(
        &self,
        expected: &WorkNode,
        change: CardChange,
        orders: Vec<OrderWrite>,
        line: ChangeLine,
        columns: &DeclaredColumns,
    ) -> impl Future<Output = Result<WorkNode, WorkError>> {
        self.change_card_read_at(
            expected,
            change,
            orders,
            line,
            columns,
            None,
            (Vec::new(), Vec::new()),
        )
    }

    /// [`change_card`](Self::change_card) with the links the card's text
    /// makes, replacing the ones it had, in the same ONE write: each linked
    /// file not already on the card is attached to it. Every link is checked
    /// before anything is written, as a new item's are.
    ///
    /// # Errors
    /// As [`change_card`](Self::change_card), plus every refusal of
    /// [`LinkError`] a link meets.
    pub fn change_card_with_links(
        &self,
        expected: &WorkNode,
        change: CardChange,
        line: ChangeLine,
        columns: &DeclaredColumns,
        links: ItemLinks,
    ) -> impl Future<Output = Result<WorkNode, WorkError>> {
        // Boxed and plain, as [`Self::change_card_read_at`] is, for the same reason.
        Box::pin(self.change_card_landing(
            expected,
            change,
            Some(LinkChange::Replace(links)),
            Vec::new(),
            line,
            columns,
            None,
            (Vec::new(), Vec::new()),
        ))
    }

    /// [`change_card`](Self::change_card) with the card's links changed by key in the same
    /// ONE write: each key in `remove` goes, each link in `add` joins, and every other link
    /// stays exactly as stored, its pin and target untouched, so nothing is resolved again.
    ///
    /// # Errors
    /// As [`change_card`](Self::change_card), plus [`LinkError::KeyUnknown`] for a key to
    /// remove that the card does not hold, [`LinkError::KeyTaken`] for a key to add that it
    /// keeps, [`LinkError::DuplicateKey`] for a key named twice, and every refusal of
    /// [`LinkError`] an added link meets.
    pub fn change_card_links_by_key(
        &self,
        expected: &WorkNode,
        change: CardChange,
        line: ChangeLine,
        columns: &DeclaredColumns,
        add: ItemLinks,
        remove: Vec<String>,
    ) -> impl Future<Output = Result<WorkNode, WorkError>> {
        // Boxed and plain, as [`Self::change_card_read_at`] is, for the same reason.
        Box::pin(self.change_card_landing(
            expected,
            change,
            Some(LinkChange::ByKey { add, remove }),
            Vec::new(),
            line,
            columns,
            None,
            (Vec::new(), Vec::new()),
        ))
    }

    /// [`change_card`](Self::change_card), a move landing with the node of
    /// the column it moves into as `guard` read it, or as read now, and with
    /// `queue_parts`, the queue's own rows and riders, in the same write. Its rows land
    /// after the card's, and its riders after the change line, which anchors the write.
    ///
    /// The write's future is boxed and this function is a plain one, so a move holds a
    /// pointer to it rather than its whole state, and adds no frame of its own: in a debug
    /// build each async caller's frame keeps copies of the futures it awaits, and a chain
    /// of such frames under a move can pass a 2 MiB worker stack.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn change_card_read_at(
        &self,
        expected: &WorkNode,
        change: CardChange,
        orders: Vec<OrderWrite>,
        line: ChangeLine,
        columns: &DeclaredColumns,
        guard: Option<ColumnGuard>,
        queue_parts: queue::WriteParts,
    ) -> impl Future<Output = Result<WorkNode, WorkError>> {
        Box::pin(self.change_card_landing(
            expected,
            change,
            None,
            orders,
            line,
            columns,
            guard,
            queue_parts,
        ))
    }

    #[allow(clippy::too_many_arguments)]
    async fn change_card_landing(
        &self,
        expected: &WorkNode,
        change: CardChange,
        links: Option<LinkChange>,
        orders: Vec<OrderWrite>,
        line: ChangeLine,
        columns: &DeclaredColumns,
        guard: Option<ColumnGuard>,
        queue_parts: queue::WriteParts,
    ) -> Result<WorkNode, WorkError> {
        expect_kind(expected, WorkNodeKind::Card)?;
        if expected.column.is_none() {
            return Err(WorkError::NotABoardCard {
                id: expected.id.clone(),
            });
        }
        if let Some(column) = &change.column {
            columns.admit(column)?;
        }
        if let Some(title) = &change.title {
            if title.trim().is_empty() {
                return Err(WorkError::EmptyTitle);
            }
            one_plain_line(title)?;
        }
        for (field, tag) in [("kind", &change.card_kind), ("colour", &change.colour)] {
            checked_tag(field, tag.as_ref().and_then(Option::as_deref))?;
        }
        check_recipients(&line.to)?;
        if let Some(to) = &change.to {
            check_recipients(to)?;
        }
        if let Some(editors) = &change.editors {
            check_recipients(editors)?;
        }
        for write in &orders {
            columns.admit(&write.column)?;
        }
        let now = self.current(expected).await?;
        let own_to = change.to.as_deref().unwrap_or(&[]);
        let resolved = match links {
            Some(LinkChange::Replace(links)) => Some(
                self.resolve_links(
                    &expected.id,
                    &line.author,
                    Some(&expected.id),
                    own_to,
                    links,
                )
                .await?,
            ),
            Some(LinkChange::ByKey { add, remove }) => {
                let kept = links_kept_by_key(
                    &now.links,
                    add.links.iter().map(|l| l.key.as_str()),
                    &remove,
                )?;
                let added = self
                    .resolve_links(&expected.id, &line.author, Some(&expected.id), own_to, add)
                    .await?;
                Some(ResolvedLinks::joined(kept, added))
            }
            None => None,
        };
        let final_links = resolved.as_ref().map_or(&now.links, |r| &r.links);
        line.author
            .enforce_link_text(
                self.author_ids.as_ref(),
                now.check_changed_text(change.body.as_deref().unwrap_or(&now.body), final_links),
            )
            .await?;
        // Links that resolve to what the card holds, with nothing else
        // changed, are no edit: no version, no thread line.
        if let Some(resolved) = &resolved
            && change.is_empty()
            && orders.is_empty()
            && resolved.riders.is_empty()
            && queue_parts.0.is_empty()
            && queue_parts.1.is_empty()
            && now.links == resolved.links
        {
            return Ok(now);
        }
        // Known by id once every check on the request has passed, so a refused
        // change keeps no new id, and before the card's next version is copied
        // from it, so the version handed back is the one stored.
        let mut line = line;
        line.author = self.identified(line.author).await?;
        let into = change.column.clone();
        let author = line.author.clone();

        let mut riders = Vec::new();
        let mut revisions: Vec<(WorkNode, WorkNode)> = Vec::new();
        let mut moves = None;
        let card_after = if change.is_empty() && resolved.is_none() {
            now
        } else {
            let mut next = now;
            if let Some(resolved) = resolved {
                moves = Some(self.link_edge_moves(&next, &resolved.edges).await?);
                next.links = resolved.links;
                riders.extend(resolved.riders);
            }
            change.apply(&mut next);
            next.author = line.author.clone();
            next.uuid = Uuid::new_v4();
            revisions.push((expected.clone(), next.clone()));
            next
        };
        for write in orders {
            let read = self.order_node(&write, &line.author).await?;
            let mut next = read.clone();
            next.order = Some(write.cards);
            next.author = line.author.clone();
            next.uuid = Uuid::new_v4();
            revisions.push((read, next));
        }
        let (rows, queue_riders) = queue_parts;
        revisions.extend(rows);
        // The thread line first: a write that creates nodes is anchored on
        // its first rider.
        riders.insert(0, self.change_rider(&expected.id, line)?);
        riders.extend(queue_riders);
        let moves = moves.filter(|m| !m.is_empty());
        self.land_into(
            revisions,
            riders,
            moves.as_ref(),
            into.as_deref(),
            columns,
            &author,
            guard,
        )
        .await?;
        Ok(card_after)
    }

    /// The `refers_to` edges an edit of `card` moves so they match `wanted`,
    /// the edges its new links carry. An edge opens for each wanted target
    /// not already referred to; an edge closes only where a link opened it
    /// and the new links no longer name its target, so an edge the card was
    /// made with as a related ref stays.
    async fn link_edge_moves(
        &self,
        card: &WorkNode,
        wanted: &[(WorkEdgeKind, NodeId)],
    ) -> Result<EdgeMoves, WorkError> {
        let wanted: BTreeSet<&NodeId> = wanted
            .iter()
            .filter(|(kind, _)| *kind == WorkEdgeKind::RefersTo)
            .map(|(_, id)| id)
            .collect();
        let open: Vec<Edge> = self
            .open_edges(Some(&card.id), None)
            .await?
            .into_iter()
            .filter(|e| e.relation_kind.as_deref() == Some(WorkEdgeKind::RefersTo.as_str()))
            .collect();
        let referred: BTreeSet<&NodeId> = open.iter().map(|e| &e.to).collect();
        let unwanted: Vec<&Edge> = open
            .iter()
            .filter(|e| links_item(&card.links, &e.to) && !wanted.contains(&e.to))
            .collect();
        // The card version an edge opened with is the one written in the same
        // write, so whether that version linked the target says whether a link
        // opened the edge. Related refs are made only with a card, and no path
        // makes a card with both related refs and links, so this needs nothing
        // stored beyond what every card already holds, old cards included.
        // Only the versions the unwanted edges opened with are read, one row each,
        // so dropping a link costs what the drop names, never the board's history.
        let mut opened_by_link = BTreeMap::<Snapshot, Option<WorkNode>>::new();
        for edge in &unwanted {
            let start = edge.version.snapshot_start;
            if opened_by_link.contains_key(&start) {
                continue;
            }
            let rows: Vec<Node> = self
                .storage
                .nodes_by_ids_at(&self.scope, std::slice::from_ref(&card.id), start)
                .try_collect()
                .await?;
            let version = match rows.iter().find(|row| row.version.snapshot_start == start) {
                Some(row) => Some(decode(row)?),
                None => None,
            };
            opened_by_link.insert(start, version);
        }
        let close = unwanted
            .into_iter()
            .filter(|e| {
                opened_by_link
                    .get(&e.version.snapshot_start)
                    .and_then(Option::as_ref)
                    .is_some_and(|v| links_item(&v.links, &e.to))
            })
            .cloned()
            .collect();
        Ok(EdgeMoves {
            from: card.id.clone(),
            kind: WorkEdgeKind::RefersTo,
            open: wanted
                .into_iter()
                .filter(|id| !referred.contains(id))
                .cloned()
                .collect(),
            close,
        })
    }

    /// Lands `revisions`, `riders` and the edge `moves` of a revised node in
    /// one write. With `into`, the column a
    /// card is written into, the write also lands that column's node,
    /// anchored on the version `guard` read or one read now; another card
    /// landing in the column first makes it read the node again, and a
    /// removal marking the column refuses the write.
    #[allow(clippy::too_many_arguments)]
    async fn land_into(
        &self,
        revisions: Vec<(WorkNode, WorkNode)>,
        riders: Vec<Rider>,
        moves: Option<&EdgeMoves>,
        into: Option<&str>,
        columns: &DeclaredColumns,
        author: &Author,
        guard: Option<ColumnGuard>,
    ) -> Result<(), WorkError> {
        let Some(column) = into else {
            return self.land_revisions(revisions, riders, moves, None).await;
        };
        let mut guard = match guard {
            Some(guard) => guard,
            None => self.column_guard(column, columns).await?,
        };
        let retry = WriteRetry::new(self.lock);
        loop {
            let landed = self
                .land_revisions(
                    revisions.clone(),
                    riders.clone(),
                    moves,
                    Some((&guard, author)),
                )
                .await;
            match landed {
                // Read again even when no retry is left, so a removal that
                // marked the column is the refusal, not the drift it caused.
                Err(drift @ WorkError::Drift { .. }) if drift_on(&drift, &guard) => {
                    guard = self.column_guard(column, columns).await?;
                    if !retry.again() {
                        return Err(drift);
                    }
                }
                other => return other,
            }
        }
    }

    /// The thread line `line` as a new comment on `card`, not yet written.
    fn change_rider(&self, card: &NodeId, line: ChangeLine) -> Result<Rider, WorkError> {
        let key = Uuid::new_v4().to_string();
        let mut node = WorkNode::fresh(
            self.id_for(WorkNodeKind::Comment, &key)?,
            WorkNodeKind::Comment,
            line.author,
            line.body,
        );
        node.notify = Some(!line.to.is_empty());
        node.to = line.to;
        node.change = Some(line.change);
        node.sent_at = Some(now_rfc3339().map_err(|reason| WorkError::Clock { reason })?);
        Ok(Rider {
            node,
            key,
            links: vec![(WorkEdgeKind::On, card.clone())],
        })
    }

    /// Lands every `(read, next)` revision, every rider, and the edge `moves`
    /// of one revised node in ONE write. Each
    /// revised node is anchored on the version and content it was read at, so
    /// a rival that moved any of them first refuses all of it as
    /// [`WorkError::Drift`].
    async fn land_revisions(
        &self,
        mut revisions: Vec<(WorkNode, WorkNode)>,
        mut riders: Vec<Rider>,
        moves: Option<&EdgeMoves>,
        guard: Option<(&ColumnGuard, &Author)>,
    ) -> Result<(), WorkError> {
        // Only a revised node may move its edges, and only beside a node the
        // write creates, which is what lets the write carry edges at all.
        if let Some(moves) = moves
            && (riders.is_empty() || !revisions.iter().any(|(read, _)| read.id == moves.from))
        {
            return Err(WorkError::Corrupt {
                id: moves.from.clone(),
                reason: "edges move only with an edit of their source and its thread line"
                    .to_owned(),
            });
        }
        let Some(first) = revisions.first().map(|(read, _)| read.id.clone()) else {
            // Nothing to anchor on: a write of riders alone is a create, which
            // looks each writer's id up itself once its checks pass.
            let mut riders = riders.into_iter();
            if let Some(rider) = riders.next() {
                self.insert_with(rider.node, &rider.key, &rider.links, Vec::new(), guard)
                    .await?;
            }
            for rider in riders {
                self.insert(rider.node, &rider.key, &rider.links).await?;
            }
            return Ok(());
        };
        let mut currents: Vec<Node> = Vec::with_capacity(revisions.len());
        let mut anchors = BTreeMap::new();
        for (read, _) in &revisions {
            let current = self.storage.get_node(&self.scope, &read.id).await?;
            let now = decode(&current)?;
            if now.uuid != read.uuid {
                return Err(WorkError::drift(read, Some(&now)));
            }
            anchors.insert(
                read.id.clone(),
                VeracityAnchor {
                    expected_snapshot_start: current.version.snapshot_start,
                    expected_content_hash: current.core.content_fingerprint(),
                },
            );
            currents.push(current);
        }
        let first_start = anchors[&first].expected_snapshot_start;
        for rider in &riders {
            for (edge, target) in &rider.links {
                // A link to a node this same write creates takes its kind from
                // there: no read can find it yet.
                let to = match riders.iter().find(|other| other.node.id == *target) {
                    Some(born) => born.node.kind,
                    None => self.read_node(target).await?.kind,
                };
                if !edge.admits(rider.node.kind, to) {
                    return Err(WorkError::IllegalEdge {
                        edge: *edge,
                        from: rider.node.kind,
                        to,
                    });
                }
            }
        }
        // Each writer's id is looked up, and a new one kept, only once every
        // check above has passed, so a refused write leaves settings.db as it
        // was.
        for (_, next) in &mut revisions {
            self.identify(next).await?;
        }
        for rider in &mut riders {
            self.identify(&mut rider.node).await?;
        }
        let mut rows: Vec<(Node, String)> = Vec::with_capacity(revisions.len());
        for (current, (_, next)) in currents.into_iter().zip(&revisions) {
            rows.push((current, encode(&next.id, &Payload::of(next))?));
        }
        let guarded = match guard {
            Some((guard, author)) => {
                Some((guard, guard.next(&self.identified(author.clone()).await?)))
            }
            None => None,
        };
        if let Some((id, anchor)) = guarded.as_ref().and_then(|(guard, _)| guard.anchor()) {
            anchors.insert(id, anchor);
        }
        // A write that creates nodes, its thread line or the column's first
        // node, is a group create anchored on every node it revises; one that
        // only revises is anchored on them all alone.
        let created = riders
            .first()
            .map(|rider| rider.node.id.clone())
            .or_else(|| {
                guarded
                    .as_ref()
                    .filter(|(guard, _)| guard.read.is_none())
                    .map(|(guard, _)| guard.id.clone())
            });
        let (_, landed) = self
            .land_forward(|at| {
                let window = SnapshotWindow::open(at);
                let mut nodes = Vec::with_capacity(rows.len() + riders.len() + 1);
                for (current, content) in &rows {
                    let mut next = current.clone();
                    next.version = window;
                    next.core.content = Some(content.clone());
                    nodes.push(next);
                }
                let mut edges = Vec::new();
                for rider in &riders {
                    nodes.push(self.row(&rider.node, &rider.key, window)?);
                    edges.extend(
                        rider
                            .links
                            .iter()
                            .map(|(kind, to)| self.edge(&rider.node.id, *kind, to, window)),
                    );
                }
                if let Some(moves) = moves {
                    for to in &moves.open {
                        edges.push(self.edge(&moves.from, moves.kind, to, window));
                    }
                    for edge in &moves.close {
                        edges.push(Edge {
                            version: edge.version.close(at)?,
                            ..edge.clone()
                        });
                    }
                }
                if let Some((guard, next)) = &guarded {
                    nodes.push(self.guard_row(guard, next, window)?);
                }
                let expect = match &created {
                    Some(gated) => CasExpectation {
                        node_id: gated.clone(),
                        expected_snapshot_start: window.snapshot_start,
                        intent: CasIntent::CreateGroup {
                            anchors: anchors.clone(),
                            moves: moves
                                .map(|m| {
                                    BTreeMap::from([(m.from.clone(), m.kind.as_str().to_owned())])
                                })
                                .unwrap_or_default(),
                        },
                    },
                    None => CasExpectation {
                        node_id: first.clone(),
                        expected_snapshot_start: first_start,
                        intent: CasIntent::VeracityWrite {
                            anchors: anchors.clone(),
                        },
                    },
                };
                Ok((
                    ChangeSet {
                        scope: self.scope.clone(),
                        evict_file_paths: Vec::new(),
                        nodes,
                        edges,
                    },
                    expect,
                ))
            })
            .await?;
        if let Err(StorageError::CasDrift {
            id: drifted,
            cause: CasDriftCause::AnchorDrift | CasDriftCause::TargetAbsent,
            ..
        }) = &landed
            && let Some((guard, _)) = guarded.iter().find(|(guard, _)| guard.id == *drifted)
        {
            return Err(self.guard_lost(guard).await?);
        }
        match landed {
            Ok(_) => Ok(()),
            Err(StorageError::CasDrift {
                id: drifted,
                cause: CasDriftCause::AnchorDrift | CasDriftCause::TargetAbsent,
                ..
            }) if anchors.contains_key(&drifted) => {
                let Some((read, _)) = revisions.iter().find(|(read, _)| read.id == drifted) else {
                    return Err(WorkError::Corrupt {
                        id: drifted,
                        reason: "a drifted anchor names no revision".to_owned(),
                    });
                };
                Err(self.drifted(read).await?)
            }
            Err(other) => Err(other.into()),
        }
    }

    /// Lands `next` as the new version of the row `stored`, which cannot be read, so
    /// nothing here decodes it. The write is anchored on that row's own bytes. Answers
    /// false, with nothing landed, when a rival wrote over them first.
    async fn land_over_unreadable(
        &self,
        stored: &Node,
        next: &mut WorkNode,
    ) -> Result<bool, WorkError> {
        self.identify(next).await?;
        let next = &*next;
        let anchors = BTreeMap::from([(
            stored.core.id.clone(),
            VeracityAnchor {
                expected_snapshot_start: stored.version.snapshot_start,
                expected_content_hash: stored.core.content_fingerprint(),
            },
        )]);
        let name = stored.core.name.as_str();
        let (_, landed) = self
            .land_forward(|at| {
                Ok((
                    ChangeSet {
                        scope: self.scope.clone(),
                        evict_file_paths: Vec::new(),
                        nodes: vec![self.row(next, name, SnapshotWindow::open(at))?],
                        edges: Vec::new(),
                    },
                    CasExpectation {
                        node_id: stored.core.id.clone(),
                        expected_snapshot_start: stored.version.snapshot_start,
                        intent: CasIntent::VeracityWrite {
                            anchors: anchors.clone(),
                        },
                    },
                ))
            })
            .await?;
        match landed {
            Ok(_) => Ok(true),
            Err(StorageError::CasDrift {
                cause: CasDriftCause::AnchorDrift | CasDriftCause::TargetAbsent,
                ..
            }) => Ok(false),
            Err(other) => Err(other.into()),
        }
    }

    /// Every question asked from the desktop terminal `terminal` that already
    /// told the person about that terminal's wait, lowest id first: one whose
    /// phone push went out ([`ReceiptStage::Pushed`]), that is unanswered, on
    /// a card still on the board. Read at one snapshot, in the same few
    /// statements however many questions the board holds.
    ///
    /// The desktop asks this on every idle notice, so it reads the board's
    /// questions and only what hangs on those asked from `terminal`: their
    /// answers, receipts, edges and cards. The questions themselves are every
    /// question on the board, since no index finds a question by its terminal.
    ///
    /// # Errors
    /// Malformed row or storage failure.
    pub async fn questions_covering(&self, terminal: &str) -> Result<Vec<NodeId>, WorkError> {
        let head = self.terminal_questions_head(terminal).await?;
        let mut covering = Vec::new();
        for id in head.ids_of(WorkNodeKind::Question) {
            if head.node(&id)?.terminal.as_deref() != Some(terminal)
                || !head.sources_into(&id, WorkEdgeKind::Answers).is_empty()
                || !head
                    .receipts_of(&id)?
                    .iter()
                    .any(|r| r.stage == ReceiptStage::Pushed)
            {
                continue;
            }
            let card = head
                .edges_from(&id)?
                .into_iter()
                .find(|e| e.kind == WorkEdgeKind::On)
                .ok_or_else(|| WorkError::Corrupt {
                    id: id.clone(),
                    reason: "question hangs on no card".to_owned(),
                })?;
            if head.node(&card.to)?.archived {
                continue;
            }
            covering.push(id);
        }
        Ok(covering)
    }

    /// The board at one pin as far as [`questions_covering`](Self::questions_covering)
    /// reads it for `terminal`: every question, and for each one asked from
    /// `terminal` the answers into it, every edge out of it and the cards they
    /// reach, and for each of those still unanswered its receipts. A row the
    /// whole board holds that this leaves out is one that read never reaches.
    async fn terminal_questions_head(&self, terminal: &str) -> Result<WorkHead, WorkError> {
        let (at, mut rows) = self.pinned_question_rows().await?;
        // A question that does not decode is left to the read, which fails on it
        // where a read of the whole board would.
        let asked: Vec<NodeId> = rows
            .iter()
            .filter(|row| {
                decode(row).is_ok_and(|q| {
                    q.kind == WorkNodeKind::Question && q.terminal.as_deref() == Some(terminal)
                })
            })
            .map(|row| row.core.id.clone())
            .collect();
        let edges_at = |ids: Vec<NodeId>, incoming: bool, kinds: Vec<String>| async move {
            let edges: Vec<Edge> = self
                .storage
                .edges_by_ids_at(&self.scope, &ids, incoming, &kinds, at)
                .try_collect()
                .await?;
            Ok::<_, WorkError>(edges)
        };
        let answers = edges_at(
            asked.clone(),
            true,
            vec![WorkEdgeKind::Answers.as_str().to_owned()],
        )
        .await?;
        let open: Vec<NodeId> = asked
            .iter()
            .filter(|id| !answers.iter().any(|edge| edge.to == **id))
            .cloned()
            .collect();
        // A Compact file's receipts are its table rows, held below.
        let receipts = match self.format {
            BoardFormat::Legacy => {
                edges_at(
                    open.clone(),
                    true,
                    vec![WorkEdgeKind::ReceiptOf.as_str().to_owned()],
                )
                .await?
            }
            BoardFormat::Compact => Vec::new(),
            BoardFormat::Lean => return Err(lean_not_built("the open questions read")),
        };
        let outgoing = edges_at(open.clone(), false, Vec::new()).await?;
        let mut named: Vec<NodeId> = receipts.iter().map(|edge| edge.from.clone()).collect();
        named.extend(
            outgoing
                .iter()
                .filter(|edge| edge.relation_kind.as_deref() == Some(WorkEdgeKind::On.as_str()))
                .map(|edge| edge.to.clone()),
        );
        named.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        named.dedup();
        let more: Vec<Node> = self
            .storage
            .nodes_by_ids_at(&self.scope, &named, at)
            .try_collect()
            .await?;
        rows.extend(more);
        let mut head = self.view_of(
            rows.into_iter(),
            answers.into_iter().chain(receipts).chain(outgoing),
            at,
        );
        head.hold_receipts_of(self, &open).await?;
        Ok(head)
    }

    /// One mark and every question row open at it. The id range reads what is
    /// open now, which is what was open at the mark only when no write landed
    /// across the read; when one did, the rows come from the pinned read of the
    /// kind, at a scan's cost.
    async fn pinned_question_rows(&self) -> Result<(Snapshot, Vec<Node>), WorkError> {
        let at = self.high_water().await?;
        let ids = NodeIdBuilder::new(&self.artifact)
            .segment(WorkNodeKind::Question.segment())
            .build();
        let rows: Vec<Node> = self
            .storage
            .open_nodes_with_id_prefix(&self.scope, &format!("{ids}/"))
            .try_collect()
            .await?;
        if self.high_water().await? == at {
            return Ok((at, rows));
        }
        let rows: Vec<Node> = self
            .storage
            .nodes(NodeQuery {
                scope: Some(self.scope.clone()),
                kinds: vec![WorkNodeKind::Question.as_str().into()],
                snapshot: Some(SnapshotPredicate::At(at)),
                ..NodeQuery::default()
            })
            .try_collect()
            .await?;
        Ok((at, rows))
    }

    /// Every node of `kind` at HEAD, cursor-drained.
    ///
    /// # Errors
    /// Malformed row or storage failure.
    pub async fn nodes_of(&self, kind: WorkNodeKind) -> Result<Vec<WorkNode>, WorkError> {
        let rows: Vec<Node> = self
            .storage
            .nodes(NodeQuery {
                scope: Some(self.scope.clone()),
                kinds: vec![kind.as_str().into()],
                ..NodeQuery::default()
            })
            .try_collect()
            .await?;
        rows.iter().map(decode).collect()
    }

    /// `id` at HEAD with the window it has been current for.
    ///
    /// # Errors
    /// Missing node, malformed row, or storage failure.
    pub async fn node_version(&self, id: &NodeId) -> Result<WorkNodeVersion, WorkError> {
        let row = self.storage.get_node(&self.scope, id).await?;
        Ok(WorkNodeVersion {
            node: decode(&row)?,
            window: row.version,
        })
    }

    /// Every stored version of `id`, oldest first.
    ///
    /// # Errors
    /// Missing node, malformed row, or storage failure.
    pub async fn history(&self, id: &NodeId) -> Result<Vec<WorkNodeVersion>, WorkError> {
        let kind = self.read_node(id).await?.kind;
        // Every edit asks who made its card, so this read must cost one card's
        // versions, never every version of every node of its kind. No upper pin:
        // the history is every committed version there is. The pin bounds a
        // version's start only, so it equals the stored open end
        // (`hylla_model::axes::OPEN`) without meaning it: no start reaches it,
        // and each version's end, NULL or the open end, reads as HEAD.
        let rows: Vec<Node> = self
            .storage
            .node_versions_by_ids_at(
                &self.scope,
                std::slice::from_ref(id),
                Snapshot::new(i64::MAX),
            )
            .try_filter(|node| std::future::ready(node.core.kind.as_str() == kind.as_str()))
            .try_collect()
            .await?;
        let mut history = rows
            .iter()
            .map(|row| {
                Ok(WorkNodeVersion {
                    node: decode(row)?,
                    window: row.version,
                })
            })
            .collect::<Result<Vec<_>, WorkError>>()?;
        history.sort_by_key(|v| v.window.snapshot_start);
        Ok(history)
    }

    /// Who made `id`: system for a project-owned card, otherwise its first writer.
    /// A card is never sent to its maker.
    ///
    /// # Errors
    /// Missing node, malformed row, or storage failure.
    pub async fn maker(&self, id: &NodeId) -> Result<Author, WorkError> {
        let history = self.history(id).await?;
        let Some((first, rest)) = history.split_first() else {
            return Err(WorkError::Corrupt {
                id: id.clone(),
                reason: "a node with no stored version".to_owned(),
            });
        };
        Ok(rest
            .last()
            .unwrap_or(first)
            .node
            .effective_maker(&first.node.author))
    }

    /// First writers of just the requested cards at one pin. The storage stream
    /// orders each id oldest first; don't decode later versions or unrelated cards.
    ///
    /// # Errors
    /// A malformed first row or storage failure.
    pub async fn first_card_authors_at(
        &self,
        ids: &[NodeId],
        at: Snapshot,
    ) -> Result<BTreeMap<NodeId, Author>, WorkError> {
        let mut first = BTreeMap::new();
        if ids.is_empty() {
            return Ok(first);
        }
        let mut rows = self.storage.node_versions_by_ids_at(&self.scope, ids, at);
        while let Some(row) = rows.try_next().await? {
            if row.core.kind.as_str() == WorkNodeKind::Card.as_str()
                && !first.contains_key(&row.core.id)
            {
                first.insert(row.core.id.clone(), decode(&row)?.author);
            }
        }
        Ok(first)
    }

    /// The first stored version of every node of `kind`, closed or open, by id:
    /// what each was when it was created. One read for the whole kind, where
    /// [`history`](Self::history) per node would read every version once per node.
    ///
    /// # Errors
    /// Malformed row or storage failure.
    pub async fn first_versions(
        &self,
        kind: WorkNodeKind,
    ) -> Result<BTreeMap<NodeId, WorkNodeVersion>, WorkError> {
        let rows: Vec<Node> = self
            .storage
            .nodes(NodeQuery {
                scope: Some(self.scope.clone()),
                kinds: vec![kind.as_str().into()],
                snapshot: Some(SnapshotPredicate::AtOrAfter(Snapshot::committed(0)?)),
                ..NodeQuery::default()
            })
            .try_collect()
            .await?;
        let mut first: BTreeMap<NodeId, &Node> = BTreeMap::new();
        for row in &rows {
            let earlier = first
                .get(&row.core.id)
                .is_none_or(|held| row.version.snapshot_start < held.version.snapshot_start);
            if earlier {
                first.insert(row.core.id.clone(), row);
            }
        }
        first
            .into_iter()
            .map(|(id, row)| {
                Ok((
                    id,
                    WorkNodeVersion {
                        node: decode(row)?,
                        window: row.version,
                    },
                ))
            })
            .collect()
    }

    /// Reads a node's outgoing edges at HEAD. An edge of a kind this build
    /// does not know is skipped and its kind noted for
    /// [`take_unknown_edge_kinds`](Self::take_unknown_edge_kinds).
    ///
    /// # Errors
    /// An edge with no kind, or storage failure.
    pub async fn edges_from(&self, id: &NodeId) -> Result<Vec<WorkEdge>, WorkError> {
        let rows: Vec<Edge> = self
            .storage
            .edges(EdgeQuery {
                scope: Some(self.scope.clone()),
                from: Some(id.clone()),
                ..EdgeQuery::default()
            })
            .try_collect()
            .await?;
        decode_edges(&rows, &self.unknown_edge_kinds)
    }

    /// Whether `node` is `card` or hangs on it: a comment, question or outcome
    /// by its `on` edge, an answer through its question's.
    ///
    /// # Errors
    /// Malformed edge row or storage failure.
    pub async fn hangs_on(&self, node: &WorkNode, card: &NodeId) -> Result<bool, WorkError> {
        let edge_to = |kind: WorkEdgeKind, id: &NodeId| {
            let id = id.clone();
            async move {
                Ok::<_, WorkError>(
                    self.edges_from(&id)
                        .await?
                        .into_iter()
                        .find(|e| e.kind == kind)
                        .map(|e| e.to),
                )
            }
        };
        Ok(match node.kind {
            WorkNodeKind::Card => node.id == *card,
            WorkNodeKind::Comment | WorkNodeKind::Question | WorkNodeKind::Outcome => {
                edge_to(WorkEdgeKind::On, &node.id).await?.as_ref() == Some(card)
            }
            WorkNodeKind::Answer => match edge_to(WorkEdgeKind::Answers, &node.id).await? {
                Some(question) => {
                    edge_to(WorkEdgeKind::On, &question).await?.as_ref() == Some(card)
                }
                None => false,
            },
            _ => false,
        })
    }

    /// `policy`, also refusing this graph's own data folder, so a probe made
    /// with it refuses before any write what [`attach`](Self::attach) would
    /// refuse after the writes before it.
    #[must_use]
    pub fn attach_policy(&self, policy: AttachPolicy) -> AttachPolicy {
        match &self.hylla_data {
            Some(dir) => policy.refusing_hylla_data(dir),
            None => policy,
        }
    }

    /// Records `file` as attached to `target`: a new attachment node holding
    /// the file's path, size, hash, media type and the time it was attached,
    /// with its `attached_to` edge, in one guarded write. The file itself is
    /// never copied.
    ///
    /// # Errors
    /// [`WorkError::UnknownRef`] for a missing target,
    /// [`WorkError::IllegalEdge`] for a target that takes no attachment, or as
    /// [`create`](Self::create).
    pub async fn attach(
        &self,
        target: &NodeId,
        author: Author,
        file: AttachmentFile,
    ) -> Result<WorkNode, WorkError> {
        match self.storage.get_node(&self.scope, target).await {
            Ok(_) => {}
            Err(StorageError::NodeNotFound { .. }) => {
                return Err(WorkError::UnknownRef { id: target.clone() });
            }
            Err(other) => return Err(other.into()),
        }
        let rider = self.attachment_rider(author, file, target, Uuid::new_v4().to_string())?;
        self.insert(rider.node, &rider.key, &rider.links).await
    }

    /// Keys for `count` files written together. Files of one write share a
    /// snapshot, so their ids alone order them, and these sort as listed.
    fn ordered_keys(count: usize) -> impl Iterator<Item = String> {
        let base = Uuid::new_v4();
        (0..count).map(move |i| format!("{base}.{i:06}"))
    }

    /// A new attachment node for `file` under `key`, attached to `target`, not
    /// yet written.
    fn attachment_rider(
        &self,
        author: Author,
        file: AttachmentFile,
        target: &NodeId,
        key: String,
    ) -> Result<Rider, WorkError> {
        // The probe that made `file` knew nothing of this graph's own folder.
        if let Some(reason) = self
            .hylla_data
            .as_deref()
            .and_then(|dir| file.hylla_data_refusal(dir))
        {
            return Err(WorkError::AttachmentPath {
                path: file.path().to_owned(),
                reason,
            });
        }
        // The name rides the body so a text search finds the attachment.
        let mut node = WorkNode::fresh(
            self.id_for(WorkNodeKind::Attachment, &key)?,
            WorkNodeKind::Attachment,
            author,
            file.file_name().to_owned(),
        );
        node.attachment = Some(file.added_now()?);
        Ok(Rider {
            node,
            key,
            links: vec![(WorkEdgeKind::AttachedTo, target.clone())],
        })
    }

    /// Writes the comment `new` on the board card `card` with `files` attached
    /// to it, each marked copy linked to the file it was made from, as ONE
    /// write: a reader never sees the comment without its files, and a send
    /// that got no reply and is sent again is refused whole as already there.
    ///
    /// A copy's original must be a file on `card` or in its thread, or an
    /// earlier file of this write, so the copy and its original are always
    /// read, and deleted, with one card.
    ///
    /// # Errors
    /// [`WorkError::WrongKind`] for anything but a comment, or a `card` that
    /// is not a card; [`WorkError::UnknownAttachment`],
    /// [`WorkError::CopyOfElsewhere`] or [`WorkError::CopyOfNotEarlier`] for
    /// an original refused; otherwise as [`create`](Self::create) and
    /// [`attach`](Self::attach).
    pub async fn comment_with_files(
        &self,
        new: NewWorkNode,
        card: &NodeId,
        files: Vec<NewAttachment>,
    ) -> Result<(WorkNode, Vec<WorkNode>), WorkError> {
        self.entry_with_files(new, card, files, EntryMeta::default())
            .await
    }

    /// [`comment_with_files`](Self::comment_with_files) for a comment that
    /// says what it is and whether it notifies.
    ///
    /// # Errors
    /// As [`comment_with_files`](Self::comment_with_files) and
    /// [`create_entry`](Self::create_entry).
    pub async fn entry_with_files(
        &self,
        new: NewWorkNode,
        card: &NodeId,
        files: Vec<NewAttachment>,
        meta: EntryMeta,
    ) -> Result<(WorkNode, Vec<WorkNode>), WorkError> {
        let id = self.id_for(new.kind, &new.key)?;
        expect_kind_of(&id, new.kind, WorkNodeKind::Comment)?;
        self.entry_with_links(new, card, files, meta, ItemLinks::none())
            .await
    }

    /// [`entry_with_files`](Self::entry_with_files) carrying `links`, in the
    /// same ONE write: each linked file not already on the card is attached
    /// to the entry, and each linked card or comment gets a `refers_to`
    /// edge. Every link is checked before anything is written. The entry is
    /// a comment, a question or an outcome, each written on the card as
    /// [`create_entry`](Self::create_entry) writes it.
    ///
    /// # Errors
    /// As [`entry_with_files`](Self::entry_with_files), with
    /// [`WorkError::WrongKind`] for any other kind; plus every refusal of
    /// [`LinkError`] a link meets, and [`WorkError::UnknownRef`] for a target
    /// that does not exist.
    pub async fn entry_with_links(
        &self,
        new: NewWorkNode,
        card: &NodeId,
        files: Vec<NewAttachment>,
        meta: EntryMeta,
        links: ItemLinks,
    ) -> Result<(WorkNode, Vec<WorkNode>), WorkError> {
        self.linked_entry(new, card, files, meta, links, false)
            .await
    }

    /// [`escalate_entry`](Self::escalate_entry) carrying `links`, in the same ONE write, as
    /// [`entry_with_links`](Self::entry_with_links) writes them.
    ///
    /// # Errors
    /// As [`escalate_entry`](Self::escalate_entry) and
    /// [`entry_with_links`](Self::entry_with_links).
    pub async fn escalate_with_links(
        &self,
        new: NewWorkNode,
        card: &NodeId,
        meta: EntryMeta,
        links: ItemLinks,
    ) -> Result<(WorkNode, Vec<WorkNode>), WorkError> {
        self.linked_entry(new, card, Vec::new(), meta, links, true)
            .await
    }

    /// The one write of a comment, question or outcome with its files and links; a comment is
    /// sent as an escalation when `escalated`, which no other kind can be.
    async fn linked_entry(
        &self,
        new: NewWorkNode,
        card: &NodeId,
        files: Vec<NewAttachment>,
        meta: EntryMeta,
        links: ItemLinks,
        escalated: bool,
    ) -> Result<(WorkNode, Vec<WorkNode>), WorkError> {
        let id = self.id_for(new.kind, &new.key)?;
        let kind = new.kind;
        match kind {
            WorkNodeKind::Comment => {}
            WorkNodeKind::Question | WorkNodeKind::Outcome if !escalated => {}
            _ => expect_kind_of(&id, kind, WorkNodeKind::Comment)?,
        }
        expect_kind(&self.read_node(card).await?, WorkNodeKind::Card)?;
        let mut riders: Vec<Rider> = Vec::with_capacity(files.len());
        let keys = Self::ordered_keys(files.len());
        for ((index, NewAttachment { file, copy_of }), key) in
            files.into_iter().enumerate().zip(keys)
        {
            let path = file.path().to_owned();
            let mut rider = self.attachment_rider(new.author.clone(), file, &id, key)?;
            let original = match copy_of {
                None => None,
                Some(CopyOf::Earlier(of)) => Some(
                    riders
                        .get(of)
                        .filter(|_| of < index)
                        .ok_or(WorkError::CopyOfNotEarlier { index, of })?
                        .node
                        .clone(),
                ),
                Some(CopyOf::Attached(original)) => {
                    Some(self.check_on_card(&original, card).await?)
                }
            };
            if let Some(original) = original {
                if original.attachment.as_ref().map(AttachmentFile::path) == Some(path.as_str()) {
                    return Err(WorkError::CopyIsOriginal { path });
                }
                rider.links.push((WorkEdgeKind::CopyOf, original.id));
            }
            riders.push(rider);
        }
        let resolved = self
            .resolve_links(&id, &new.author, Some(card), &new.to, links)
            .await?;
        let mut fresh = WorkNode::fresh(id, kind, new.author, new.body);
        fresh.to = new.to;
        fresh.links = resolved.links;
        fresh.escalated = escalated;
        Self::mark_entry(&mut fresh, meta)?;
        riders.extend(resolved.riders);
        let mut edges = vec![(WorkEdgeKind::On, card.clone())];
        edges.extend(resolved.edges);
        self.insert_with(fresh, &new.key, &edges, riders, None)
            .await
    }

    /// Every node of `card`'s thread at HEAD: the card, each comment,
    /// question and outcome on it, and each answer to one of its questions.
    async fn card_thread(&self, card: &NodeId) -> Result<Vec<WorkNode>, WorkError> {
        let into = |to: NodeId, kind: WorkEdgeKind| async move {
            let rows: Vec<Edge> = self
                .storage
                .edges(EdgeQuery {
                    scope: Some(self.scope.clone()),
                    to: Some(to),
                    ..EdgeQuery::default()
                })
                .try_collect()
                .await?;
            Ok::<_, WorkError>(
                rows.into_iter()
                    .filter(|e| e.relation_kind.as_deref() == Some(kind.as_str()))
                    .map(|e| e.from)
                    .collect::<Vec<_>>(),
            )
        };
        let mut thread = vec![self.read_node(card).await?];
        for id in into(card.clone(), WorkEdgeKind::On).await? {
            let node = self.read_node(&id).await?;
            if node.kind == WorkNodeKind::Question {
                for answer in into(id, WorkEdgeKind::Answers).await? {
                    thread.push(self.read_node(&answer).await?);
                }
            }
            thread.push(node);
        }
        Ok(thread)
    }

    /// The board identities on `card` now: see [`people_on`]. A link to a
    /// person is refused unless they are here before the item that links
    /// them is written.
    ///
    /// # Errors
    /// Malformed row or storage failure.
    pub async fn people_on_card(
        &self,
        card: &NodeId,
        names: &hylla_settings::BoardNames,
    ) -> Result<std::collections::BTreeSet<Uuid>, WorkError> {
        Ok(people_on(&self.card_thread(card).await?, names))
    }

    /// The declared defaults `card` took off and does not go to now, by
    /// current name: see [`crate::taken_off`]. Read from the card and its
    /// thread at HEAD.
    ///
    /// # Errors
    /// Malformed row or storage failure.
    pub async fn taken_off(
        &self,
        card: &WorkNode,
        names: &hylla_settings::BoardNames,
    ) -> Result<Vec<String>, WorkError> {
        let thread = self.card_thread(&card.id).await?;
        let to = thread.first().map_or(&card.to, |now| &now.to);
        Ok(board::taken_off(to, &thread, names))
    }

    /// Whether `card` has left one of the person's own columns at any time:
    /// a line in its thread records it sent whole.
    ///
    /// # Errors
    /// Malformed row or storage failure.
    pub async fn sent_from_private(&self, card: &NodeId) -> Result<bool, WorkError> {
        Ok(self.card_thread(card).await?.iter().any(|entry| {
            matches!(
                entry.change,
                Some(BoardChange::Moved { revealed: true, .. })
            )
        }))
    }

    /// The id to link each name on `card` by now: see [`person_ids_on`].
    ///
    /// # Errors
    /// Malformed row or storage failure.
    pub async fn person_ids_on_card(
        &self,
        card: &NodeId,
        names: &hylla_settings::BoardNames,
    ) -> Result<std::collections::BTreeMap<String, Uuid>, WorkError> {
        Ok(person_ids_on(&self.card_thread(card).await?, names))
    }

    /// Every attachment on `card` now: the card's own and each on an item in
    /// its thread, in thread order. A link to a file one of them already
    /// pins reuses it rather than adding another.
    ///
    /// # Errors
    /// Malformed row or storage failure.
    pub async fn card_files(&self, card: &NodeId) -> Result<Vec<WorkNode>, WorkError> {
        let thread = self.card_thread(card).await?;
        self.files_on(&thread).await
    }

    /// Whether replacing `card`'s links with `links` adds, cuts or swaps a
    /// file link. Files are compared by the attachment each link resolves to,
    /// as the write resolves them, so a kept file with other links beside it
    /// changes no file, and another line range of one kept file changes none.
    ///
    /// # Errors
    /// Malformed row or storage failure.
    pub async fn links_change_files(
        &self,
        card: &WorkNode,
        links: &ItemLinks,
    ) -> Result<bool, WorkError> {
        let on_card = self.card_files(&card.id).await?;
        let mut wanted: BTreeSet<&NodeId> = BTreeSet::new();
        for link in &links.links {
            let NewLinkTarget::File { pinned, .. } = &link.target else {
                continue;
            };
            let found = on_card.iter().find(|node| {
                node.attachment
                    .as_ref()
                    .is_some_and(|file| file.same_pin(&pinned.file))
            });
            let Some(found) = found else {
                return Ok(true);
            };
            wanted.insert(&found.id);
        }
        let linked: BTreeSet<&NodeId> = card
            .links
            .iter()
            .filter_map(|link| match &link.target {
                LinkTarget::File { attachment, .. } => Some(attachment),
                _ => None,
            })
            .collect();
        Ok(wanted != linked)
    }

    /// The attachments on each of `thread`'s nodes, in order.
    async fn files_on(&self, thread: &[WorkNode]) -> Result<Vec<WorkNode>, WorkError> {
        let mut files = Vec::new();
        for node in thread {
            files.extend(self.attachments_of(&node.id).await?);
        }
        Ok(files)
    }

    /// `given` checked and made ready for the write of the item `item` by
    /// `author` on `card` (`None` for a new card, which no one is on yet):
    /// its stored links, the attachments it adds, and its `refers_to` edges.
    /// Nothing is written.
    async fn resolve_links(
        &self,
        item: &NodeId,
        author: &Author,
        card: Option<&NodeId>,
        own_to: &[String],
        given: ItemLinks,
    ) -> Result<ResolvedLinks, WorkError> {
        let mut out = ResolvedLinks::default();
        if given.links.is_empty() {
            return Ok(out);
        }
        check_link_keys(given.links.iter().map(|l| l.key.as_str()))?;
        // Only a person or a file link is checked against the thread, so links to cards and
        // comments alone never read it: their cost stays one row per target.
        let reads_thread = given.links.iter().any(|l| {
            matches!(
                l.target,
                NewLinkTarget::Person(_) | NewLinkTarget::File { .. }
            )
        });
        let thread = match card {
            Some(card) if reads_thread => self.card_thread(card).await?,
            _ => Vec::new(),
        };
        // Whom the item itself is sent to are on the card with it, so a
        // mention picked with "@" can name them.
        let mut people = people_on(&thread, &given.names);
        people.extend(
            own_to
                .iter()
                .filter_map(|name| given.names.id_of(name))
                .filter_map(|id| Uuid::parse_str(id).ok()),
        );
        let on_card = self.files_on(&thread).await?;
        let mut keys = Self::ordered_keys(given.links.len());
        let mut related: Vec<NodeId> = Vec::new();
        // Targets whose row was just read, so the existence check below does not read it again.
        let mut found: Vec<NodeId> = Vec::new();
        for NewLink { key, target } in given.links {
            let target = match target {
                NewLinkTarget::Card(id) => {
                    self.link_target(
                        &id,
                        "card",
                        |k| k == WorkNodeKind::Card,
                        &mut related,
                        &mut found,
                    )
                    .await?;
                    LinkTarget::Card { id }
                }
                NewLinkTarget::Comment(id) => {
                    self.link_target(
                        &id,
                        "comment",
                        WorkNodeKind::is_entry,
                        &mut related,
                        &mut found,
                    )
                    .await?;
                    let card = self.entry_card(&id).await?;
                    LinkTarget::Comment { id, card }
                }
                NewLinkTarget::Person(id) => {
                    if !people.contains(&id) {
                        return Err(LinkError::NotOnCard { id }.into());
                    }
                    LinkTarget::Person { id }
                }
                NewLinkTarget::File { pinned, lines } => {
                    if let Some(range) = lines
                        && u64::from(range.end) > pinned.lines
                    {
                        return Err(LinkError::LinesPastPin {
                            path: pinned.file.path().to_owned(),
                            start: range.start,
                            end: range.end,
                            lines: pinned.lines,
                        }
                        .into());
                    }
                    if pinned.file.pinned().is_none() {
                        return Err(LinkError::NotPinned {
                            path: pinned.file.path().to_owned(),
                        }
                        .into());
                    }
                    let same = |node: &WorkNode| {
                        node.attachment
                            .as_ref()
                            .is_some_and(|f| f.same_pin(&pinned.file))
                    };
                    let attachment = match on_card
                        .iter()
                        .find(|n| same(n))
                        .or_else(|| out.riders.iter().map(|r| &r.node).find(|n| same(n)))
                    {
                        Some(found) => found.id.clone(),
                        None => {
                            let rider = self.attachment_rider(
                                author.clone(),
                                pinned.file,
                                item,
                                keys.next().unwrap_or_else(|| Uuid::new_v4().to_string()),
                            )?;
                            let id = rider.node.id.clone();
                            out.riders.push(rider);
                            id
                        }
                    };
                    LinkTarget::File { attachment, lines }
                }
            };
            out.links.push(Link { key, target });
        }
        // A found target still passes the duplicate and work-id checks; only its second
        // existence read is spared, so each card or comment link costs one row.
        self.check_related(&related, &found).await?;
        out.edges = related
            .into_iter()
            .map(|id| (WorkEdgeKind::RefersTo, id))
            .collect();
        Ok(out)
    }

    /// Refuses a card or comment target of another kind; a target already
    /// linked by this item keeps its one `refers_to` edge. A target that
    /// does not exist is left for [`check_related`](Self::check_related); one that does is
    /// noted in `found`.
    async fn link_target(
        &self,
        id: &NodeId,
        expected: &'static str,
        admits: impl Fn(WorkNodeKind) -> bool,
        related: &mut Vec<NodeId>,
        found: &mut Vec<NodeId>,
    ) -> Result<(), WorkError> {
        match self.storage.get_node(&self.scope, id).await {
            Ok(row) => {
                let kind = decode(&row)?.kind;
                if !admits(kind) {
                    return Err(LinkError::WrongTarget {
                        id: id.clone(),
                        expected,
                        found: kind,
                    }
                    .into());
                }
                if !found.contains(id) {
                    found.push(id.clone());
                }
            }
            Err(StorageError::NodeNotFound { .. }) => {}
            Err(other) => return Err(other.into()),
        }
        if !related.contains(id) {
            related.push(id.clone());
        }
        Ok(())
    }

    /// The card the thread entry `id` is on: through its `on` edge, or for an
    /// answer through the question it answers. `None` for an entry on no card.
    ///
    /// # Errors
    /// Malformed row or storage failure.
    pub async fn entry_card(&self, id: &NodeId) -> Result<Option<NodeId>, WorkError> {
        let edge_to = |id: NodeId, kind: WorkEdgeKind| async move {
            Ok::<_, WorkError>(
                self.edges_from(&id)
                    .await?
                    .into_iter()
                    .find(|e| e.kind == kind)
                    .map(|e| e.to),
            )
        };
        match WorkNodeKind::of_id(id) {
            Some(WorkNodeKind::Answer) => match edge_to(id.clone(), WorkEdgeKind::Answers).await? {
                Some(question) => edge_to(question, WorkEdgeKind::On).await,
                None => Ok(None),
            },
            _ => edge_to(id.clone(), WorkEdgeKind::On).await,
        }
    }

    /// The attachment `original`, refused unless it is on `card` or on an
    /// item in its thread.
    async fn check_on_card(&self, original: &NodeId, card: &NodeId) -> Result<WorkNode, WorkError> {
        let node = self.attachment(original).await?;
        let elsewhere = || WorkError::CopyOfElsewhere {
            original: original.clone(),
            card: card.clone(),
        };
        let target = self
            .edges_from(original)
            .await?
            .into_iter()
            .find(|e| e.kind == WorkEdgeKind::AttachedTo)
            .ok_or_else(elsewhere)?
            .to;
        let on = self.read_node(&target).await?;
        if self.hangs_on(&on, card).await? {
            Ok(node)
        } else {
            Err(elsewhere())
        }
    }

    /// The file the attachment `id` is a marked copy of, if it is one.
    ///
    /// # Errors
    /// Malformed edge row or storage failure.
    pub async fn copy_of(&self, id: &NodeId) -> Result<Option<NodeId>, WorkError> {
        Ok(self
            .edges_from(id)
            .await?
            .into_iter()
            .find(|e| e.kind == WorkEdgeKind::CopyOf)
            .map(|e| e.to))
    }

    /// The attachments on `target` at HEAD, in the order they were attached.
    ///
    /// # Errors
    /// Malformed row or storage failure.
    pub async fn attachments_of(&self, target: &NodeId) -> Result<Vec<WorkNode>, WorkError> {
        let rows: Vec<Edge> = self
            .storage
            .edges(EdgeQuery {
                scope: Some(self.scope.clone()),
                to: Some(target.clone()),
                ..EdgeQuery::default()
            })
            .try_collect()
            .await?;
        let ids = head::added_order(
            rows.iter()
                .filter(|e| e.relation_kind.as_deref() == Some(WorkEdgeKind::AttachedTo.as_str())),
        );
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            out.push(self.read_node(&id).await?);
        }
        Ok(out)
    }

    /// The attachment node `id`, and nothing else: an id of any other kind is
    /// refused, so no caller can reach a file through a node that merely
    /// mentions a path.
    ///
    /// # Errors
    /// [`WorkError::UnknownAttachment`], malformed row or storage failure.
    pub async fn attachment(&self, id: &NodeId) -> Result<WorkNode, WorkError> {
        let unknown = || WorkError::UnknownAttachment {
            id: id.as_str().to_owned(),
        };
        let node = match self.storage.get_node(&self.scope, id).await {
            Ok(row) => decode(&row)?,
            Err(StorageError::NodeNotFound { .. }) => return Err(unknown()),
            Err(other) => return Err(other.into()),
        };
        if node.kind != WorkNodeKind::Attachment || node.attachment.is_none() {
            return Err(unknown());
        }
        Ok(node)
    }

    /// The bytes of attachment `id`, verified against the size and hash
    /// recorded when it was attached, and against `policy`'s limit before any
    /// byte is read. A file a link pinned to a commit is read from that
    /// commit, never from disk ([`AttachmentFile::read_as_linked`]).
    ///
    /// # Errors
    /// As [`attachment`](Self::attachment), plus
    /// [`WorkError::AttachmentTooLarge`], [`WorkError::AttachmentGone`] and
    /// [`WorkError::AttachmentChanged`]; for a commit pin,
    /// [`LinkError::RevisionUnavailable`] and [`LinkError::PinMismatch`].
    pub async fn read_attachment(
        &self,
        id: &NodeId,
        policy: &AttachPolicy,
    ) -> Result<(WorkNode, Vec<u8>), WorkError> {
        let node = self.attachment(id).await?;
        let file = node
            .attachment
            .clone()
            .ok_or_else(|| WorkError::UnknownAttachment {
                id: id.as_str().to_owned(),
            })?;
        let policy = self.attach_policy(policy.clone());
        let bytes = tokio::task::spawn_blocking(move || file.read_as_linked(&policy))
            .await
            .map_err(|e| WorkError::AttachmentGone {
                path: node.body.clone(),
                reason: format!("read task failed: {e}"),
            })??;
        Ok((node, bytes))
    }

    /// The attachment `id` with the file an open of it shows: sized and
    /// hashed afresh under `policy` as it is on disk NOW, whatever was
    /// recorded when it was attached, since a link is followed to the file as
    /// it stands and a decision about it must be about these bytes. A file a
    /// link pinned to a commit is shown as that commit holds it, which never
    /// changes, so its record is returned as stored and the disk is not read.
    ///
    /// # Errors
    /// [`WorkError::UnknownAttachment`], or what
    /// [`AttachmentFile::probe`] refuses for the file as it is now; for a
    /// commit pin, [`WorkError::AttachmentRefused`] for a place `policy`
    /// never reads.
    pub async fn attachment_now(
        &self,
        id: &NodeId,
        policy: &AttachPolicy,
    ) -> Result<(WorkNode, AttachmentFile), WorkError> {
        let node = self.attachment(id).await?;
        let file = node
            .attachment
            .clone()
            .ok_or_else(|| WorkError::UnknownAttachment {
                id: id.as_str().to_owned(),
            })?;
        let policy = self.attach_policy(policy.clone());
        if matches!(file.pinned(), Some(LinkPin::Git { .. })) {
            if let Some(reason) = policy.refusal(std::path::Path::new(file.path())) {
                return Err(WorkError::AttachmentRefused {
                    path: file.path().to_owned(),
                    reason,
                });
            }
            return Ok((node, file));
        }
        let path = std::path::PathBuf::from(file.path());
        let media_type = file.media_type().to_owned();
        let now = tokio::task::spawn_blocking(move || {
            AttachmentFile::probe(&path, Some(&media_type), &policy)
        })
        .await
        .map_err(|e| WorkError::AttachmentGone {
            path: node.body.clone(),
            reason: format!("read task failed: {e}"),
        })??;
        Ok((node, now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The in-memory board opens in the Work role, as `open_sqlite_at` does,
    /// and each open is its own store: a card made on one is not on another.
    #[tokio::test]
    async fn the_in_memory_board_opens_in_the_work_role_and_holds_its_own_cards() {
        let first = open_in_memory().await.expect("open");
        let second = open_in_memory().await.expect("open");
        assert_eq!(first.role(), StoreRole::Work);
        assert_eq!(second.role(), StoreRole::Work);
        let first = WorkGraph::from_storage(Arc::new(first))
            .await
            .expect("schema");
        let second = WorkGraph::from_storage(Arc::new(second))
            .await
            .expect("schema");
        let columns = DeclaredColumns::new(["todo"]).expect("columns");
        let made = first
            .create_card(
                NewCard {
                    key: "only-here".to_owned(),
                    author: Author::new("orchestrator").expect("author"),
                    title: "only here".to_owned(),
                    column: "todo".to_owned(),
                    body: "body".to_owned(),
                    to: Vec::new(),
                },
                &columns,
            )
            .await
            .expect("card");
        assert!(first.node(&made.id).await.is_ok());
        assert!(matches!(
            second.node(&made.id).await,
            Err(WorkError::Storage(StorageError::NodeNotFound { .. }))
        ));
    }

    #[tokio::test]
    async fn old_drift_survives_unrelated_writes_until_repaired() {
        let work = WorkGraph::from_storage(Arc::new(open_in_memory().await.unwrap()))
            .await
            .unwrap();
        let settings = hylla_settings::SettingsDb::open_in_memory().await.unwrap();
        let board = Board::new(&work, &settings);
        let mut cascade = Cascade::new();
        cascade
            .push(hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).unwrap());
        let limits = WorkLimits::resolve(&cascade).unwrap();
        let author = Author::new("orch").unwrap();
        let id = work.id_for(WorkNodeKind::Card, "old").unwrap();
        // Seed a pre-rule row through storage, without a bypass in the writer.
        let mut old = WorkNode::fresh(
            id.clone(),
            WorkNodeKind::Card,
            author.clone(),
            "[lost](./ref/k)".into(),
        );
        old.title = Some("Old".into());
        old.column = Some("backlog".into());
        old.to = vec!["reader".into()];
        work.land_forward(|at| {
            Ok((
                ChangeSet {
                    scope: work.scope.clone(),
                    evict_file_paths: vec![],
                    nodes: vec![work.row(&old, "old", SnapshotWindow::open(at))?],
                    edges: vec![],
                },
                CasExpectation {
                    node_id: id.clone(),
                    expected_snapshot_start: at,
                    intent: CasIntent::InitializeContent {
                        expected: InitializeContentExpected::Missing,
                        requires_open: BTreeSet::new(),
                    },
                },
            ))
        })
        .await
        .unwrap()
        .1
        .unwrap();
        let old = work.node(&id).await.unwrap();
        let renamed = board
            .edit(&old, &author, Some("Renamed".into()), None, &limits)
            .await
            .unwrap();
        let named = board
            .set_editors(&renamed, &author, vec!["scribe".into()])
            .await
            .unwrap();
        let moved = work
            .move_card(
                &named,
                author.clone(),
                "waiting_on_human",
                &DeclaredColumns::new(["backlog", "waiting_on_human"]).unwrap(),
            )
            .await
            .unwrap();
        let mirror = work
            .ask_about_card(&moved, author.clone(), &limits, None)
            .await
            .unwrap();
        assert_eq!(mirror.body, old.body);
        let ordinary = NewQuestion {
            key: "ordinary".into(),
            author: author.clone(),
            title: mirror.title.unwrap(),
            body: mirror.body,
            refs: vec![],
            to: vec![],
            terminal: None,
        };
        let err = work.ask(&id, ordinary, &limits, &[]).await.unwrap_err();
        assert!(err.to_string().contains("Missing from links: k."), "{err}");
        work.record_receipt(&id, &Author::new("reader").unwrap(), ReceiptStage::Received)
            .await
            .unwrap();
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "note".into(),
                author: author.clone(),
                body: "Normal".into(),
                to: vec![],
            },
            &[(WorkEdgeKind::On, id.clone())],
        )
        .await
        .unwrap();
        let archived = work.archive_card(&moved, author.clone()).await.unwrap();
        let restored = work
            .unarchive_card(&archived, author.clone())
            .await
            .unwrap();
        assert_eq!(restored.body, old.body);
        let before = work.high_water().await.unwrap();
        let err = board
            .edit(
                &restored,
                &author,
                None,
                Some("still [lost](./ref/k)".into()),
                &limits,
            )
            .await
            .unwrap_err();
        assert!(err.to_string().contains("Missing from links: k."), "{err}");
        assert_eq!(work.high_water().await.unwrap(), before);
        board
            .edit(&restored, &author, None, Some("repaired".into()), &limits)
            .await
            .unwrap();
    }

    /// A payload names no unknown-field refusal, so a build reads a row a
    /// newer build wrote with a field it does not know, as an older build
    /// reads an answer's `question_words`.
    #[test]
    fn a_payload_with_a_field_this_build_does_not_know_still_reads() {
        let row = r#"{"uuid":"00000000-0000-0000-0000-000000000001","author":"orch","body":"yes","a_later_field":{"title":"t","body":"b","column":"todo"}}"#;
        let payload: Payload = serde_json::from_str(row).expect("unknown field ignored");
        assert_eq!(payload.body, "yes");
        assert!(payload.question_words.is_none());
    }

    #[tokio::test]
    async fn addressed_compaction_preserves_only_semantic_step_bodies() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
        let mut cascade = Cascade::new();
        cascade.push(
            hylla_config::Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML)
                .expect("storage definition"),
        );
        let graph = WorkGraph::open_at(&path, &cascade).await.expect("open");
        for (key, kind, column, expected) in [
            ("step", WorkNodeKind::Card, None, "semantic body"),
            ("card", WorkNodeKind::Card, Some("todo"), ""),
            ("comment", WorkNodeKind::Comment, None, ""),
        ] {
            let id = graph.id_for(kind, key).expect("id");
            let mut node = WorkNode::fresh(
                id,
                kind,
                Author::new("writer").expect("author"),
                "semantic body".to_owned(),
            );
            node.column = column.map(str::to_owned);
            let row = graph
                .row(&node, key, SnapshotWindow::open(Snapshot::new(0)))
                .expect("row");
            let route = addressed_route(&row).expect("route");
            let payload: serde_json::Value =
                serde_json::from_str(&route.validation_content).expect("payload");
            assert_eq!(payload["body"], expected, "{key}");
        }
    }

    #[tokio::test]
    async fn addressed_refresh_excludes_foreign_scope_and_non_item_payloads() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
        let mut cascade = Cascade::new();
        cascade.push(
            hylla_config::Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML)
                .expect("storage definition"),
        );
        let graph = WorkGraph::open_at(&path, &cascade).await.expect("open");
        for (key, kind, scope) in [
            ("local-item", WorkNodeKind::Comment, graph.scope.clone()),
            ("local-other", WorkNodeKind::Run, graph.scope.clone()),
            (
                "foreign-item",
                WorkNodeKind::Comment,
                Scope::Artifact(ArtifactRef::new("foreign.work", "other").expect("scope")),
            ),
        ] {
            let id = graph.id_for(kind, key).expect("id");
            let node = WorkNode::fresh(
                id,
                kind,
                Author::new("writer").expect("author"),
                "body".to_owned(),
            );
            let mut row = graph
                .row(
                    &node,
                    key,
                    SnapshotWindow::open(Snapshot::committed(1).expect("pin")),
                )
                .expect("row");
            row.core.scope = scope.clone();
            if key == "foreign-item" {
                row.core.id = NodeIdBuilder::new(
                    &ArtifactRef::new("foreign.work", "other").expect("artifact"),
                )
                .segment("comment")
                .segment(key)
                .build();
            }
            if key != "local-item" {
                row.core.content = Some("{".to_owned());
            }
            graph
                .storage
                .apply(ChangeSet {
                    scope,
                    nodes: vec![row],
                    edges: vec![],
                    evict_file_paths: vec![],
                })
                .await
                .expect("raw fixture");
        }
        assert!(
            graph
                .refresh_addressed_projection()
                .await
                .expect("only local items validate")
        );
    }

    /// A column's re-reads last exactly as long as the declared policy lets
    /// one write wait on a lock, and a graph that declared none re-reads
    /// nothing, so its drift is the refusal.
    #[test]
    fn column_re_reads_last_as_long_as_the_declared_lock_wait_and_no_longer() {
        let policy = WriteContention::from_millis(1_000, 3, 10, 15).unwrap();
        assert_eq!(
            WriteRetry::budget(&policy),
            std::time::Duration::from_millis(3 * 1_000 + 10 + 15)
        );
        assert!(WriteRetry::new(Some(policy)).again());
        assert!(!WriteRetry::new(None).again(), "undeclared: no re-read");
        let no_wait = WriteContention::from_millis(0, 1, 0, 0).unwrap();
        assert!(!WriteRetry::new(Some(no_wait)).again(), "a spent budget");
    }

    /// A question read that failed on stored damage is a row failure, sealed
    /// like any other. One that failed on a storage refusal no row names is
    /// not: no row holds it, so a reply that carries it fails whole, never as
    /// one row's fixed words while the rest of the reply reads on.
    #[test]
    fn a_question_read_storage_failure_is_not_a_row_failure() {
        let question =
            NodeIdBuilder::new(&ArtifactRef::new("hylla.work", "main").expect("artifact"))
                .segment(WorkNodeKind::Question.segment())
                .segment("unreadable")
                .build();
        let damaged = WorkError::QuestionRead {
            question: question.clone(),
            source: Arc::new(WorkError::Corrupt {
                id: question.clone(),
                reason: "not a work row".to_owned(),
            }),
        };
        assert!(damaged.is_row_failure(), "{damaged:?}");
        let refused = WorkError::QuestionRead {
            question,
            source: Arc::new(WorkError::Storage(
                StorageError::NodeIdentityReadUnsupported,
            )),
        };
        assert!(!refused.is_row_failure(), "{refused:?}");
    }

    /// What one `land_forward` did while a rival handle on the same file
    /// committed inside each of the first `rival_writes` builds: the outcome,
    /// how many builds it made, and how long it took.
    async fn land_against_a_rival(
        declared: bool,
        rival_writes: usize,
    ) -> (
        Result<ApplyReport, StorageError>,
        usize,
        std::time::Duration,
    ) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let dir = tempfile::tempdir().expect("tempdir");
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
        let mut cascade = Cascade::new();
        cascade.push(
            hylla_config::Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML)
                .expect("storage definition"),
        );
        cascade.push(
            hylla_config::Layer::defaults(
                "[storage.write]\nbusy_timeout_ms = 500\nmax_attempts = 2\nbase_backoff_ms = 10\nmax_backoff_ms = 10\n",
            )
            .expect("short wait"),
        );
        let graph = WorkGraph::open_at(&path, &cascade).await.expect("open");
        let graph = if declared {
            graph
        } else {
            graph.with_lock_policy(None)
        };
        let rival = Arc::new(WorkGraph::open_at(&path, &cascade).await.expect("rival"));
        let columns = DeclaredColumns::new(["waiting"]).expect("columns");
        let builds = AtomicUsize::new(0);
        let author = Author::new("orch").expect("author");
        let id = graph
            .id_for(WorkNodeKind::Comment, "landed")
            .expect("an id");
        let started = std::time::Instant::now();
        let (_, landed) = graph
            .land_forward(|at| {
                let made = builds.fetch_add(1, Ordering::SeqCst);
                if made < rival_writes {
                    // Another writer commits between this write reading the
                    // mark and taking the lock, every time.
                    let rival = Arc::clone(&rival);
                    let columns = columns.clone();
                    tokio::task::block_in_place(|| {
                        tokio::runtime::Handle::current().block_on(async move {
                            rival
                                .create_card(
                                    NewCard {
                                        key: format!("rival-{made}"),
                                        author: Author::new("rival").expect("author"),
                                        title: "Rival".to_owned(),
                                        column: "waiting".to_owned(),
                                        body: "lands first".to_owned(),
                                        to: Vec::new(),
                                    },
                                    &columns,
                                )
                                .await
                                .expect("the rival lands")
                        })
                    });
                }
                let window = SnapshotWindow::open(at);
                let node = WorkNode::fresh(
                    id.clone(),
                    WorkNodeKind::Comment,
                    author.clone(),
                    "lands after".to_owned(),
                );
                Ok((
                    ChangeSet {
                        scope: graph.scope.clone(),
                        evict_file_paths: Vec::new(),
                        nodes: vec![graph.row(&node, "landed", window)?],
                        edges: Vec::new(),
                    },
                    CasExpectation {
                        node_id: id.clone(),
                        expected_snapshot_start: window.snapshot_start,
                        intent: CasIntent::InitializeContent {
                            expected: InitializeContentExpected::Missing,
                            requires_open: BTreeSet::new(),
                        },
                    },
                ))
            })
            .await
            .expect("land_forward ran");
        (landed, builds.load(Ordering::SeqCst), started.elapsed())
    }

    fn stale(outcome: &Result<ApplyReport, StorageError>) -> bool {
        matches!(
            outcome,
            Err(StorageError::CasDrift {
                cause: CasDriftCause::StaleSnapshot,
                ..
            })
        )
    }

    /// A write another writer beat to its snapshot is rebuilt above it for
    /// as long as the DECLARED lock policy lets one write wait, never a
    /// compiled count: it lands once the rival stops, and under a rival that
    /// never stops it gives up when the declared wait is spent, typed. A
    /// graph that declared no policy rebuilds nothing: its first refusal is
    /// the outcome, typed and loud.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn land_forward_retries_for_the_declared_wait_and_not_at_all_undeclared() {
        let budget = WriteRetry::budget(
            &WriteContention::from_millis(500, 2, 10, 10).expect("the short policy"),
        );

        let (once, builds, _) = land_against_a_rival(true, 1).await;
        assert!(once.is_ok(), "{once:?}");
        assert_eq!(builds, 2, "rebuilt once above the rival, then landed");

        let (always, builds, took) = land_against_a_rival(true, usize::MAX).await;
        assert!(stale(&always), "{always:?}");
        assert!(
            builds > 8,
            "rebuilt for the declared wait, past any compiled count: {builds}"
        );
        assert!(took >= budget, "gave up after {took:?}, before {budget:?}");

        let (undeclared, builds, _) = land_against_a_rival(false, usize::MAX).await;
        assert!(stale(&undeclared), "typed: {undeclared:?}");
        assert_eq!(builds, 1, "no declared policy: no rebuild");
    }

    #[test]
    fn blank_author_is_refused() {
        assert!(matches!(Author::new("  "), Err(WorkError::EmptyAuthor)));
    }

    #[test]
    fn system_is_an_internal_author_not_a_caller_given_name() {
        assert!(matches!(
            Author::named("system"),
            Err(WorkError::SystemAuthor)
        ));
        assert_eq!(
            Author::new("system").expect("internal notice").as_str(),
            "system"
        );
        assert!(Author::named("system-helper").is_ok());
    }

    /// A caller-given name holds only the declared characters, so nothing
    /// that looks like one name can be another.
    #[test]
    fn a_named_author_holds_only_the_declared_characters() {
        for ok in ["developer", "orchestrator", "builder-2", "lane_a.b", "0"] {
            assert_eq!(Author::named(ok).expect(ok).as_str(), ok);
        }
        assert!(matches!(Author::named(""), Err(WorkError::EmptyAuthor)));
        for (name, bad) in [
            ("d\u{0435}veloper", '\u{0435}'),
            ("developer\u{200b}", '\u{200b}'),
            ("\u{feff}developer", '\u{feff}'),
            ("Developer", 'D'),
            (" developer", ' '),
            ("dev/eloper", '/'),
            ("dev\u{0301}eloper", '\u{0301}'),
        ] {
            match Author::named(name) {
                Err(WorkError::AuthorCharset { bad: got, .. }) => assert_eq!(got, bad, "{name:?}"),
                other => panic!("{name:?} was not refused: {other:?}"),
            }
        }
    }

    #[test]
    fn user_read_edges_are_separate_from_agent_receipts() {
        let edge = WorkEdgeKind::from_token("read_of").expect("typed user-read edge");
        for target in [
            WorkNodeKind::Card,
            WorkNodeKind::Comment,
            WorkNodeKind::Question,
            WorkNodeKind::Answer,
            WorkNodeKind::Notice,
        ] {
            assert!(edge.admits(WorkNodeKind::UserRead, target));
            assert!(!edge.admits(WorkNodeKind::Receipt, target));
        }
        assert!(!WorkEdgeKind::ReceiptOf.admits(WorkNodeKind::Receipt, WorkNodeKind::Notice));
        assert!(!WorkEdgeKind::ReceiptOf.admits(WorkNodeKind::UserRead, WorkNodeKind::Comment));
        for target in [
            WorkNodeKind::Run,
            WorkNodeKind::Branch,
            WorkNodeKind::Receipt,
            WorkNodeKind::UserRead,
        ] {
            assert!(!edge.admits(WorkNodeKind::UserRead, target));
        }
    }

    #[test]
    fn edge_pairings_follow_the_schema() {
        use WorkNodeKind as K;
        assert!(WorkEdgeKind::StepOf.admits(K::Card, K::Run));
        assert!(!WorkEdgeKind::StepOf.admits(K::Comment, K::Run));
        assert!(WorkEdgeKind::On.admits(K::Question, K::Card));
        assert!(!WorkEdgeKind::On.admits(K::Answer, K::Card));
        assert!(WorkEdgeKind::Answers.admits(K::Answer, K::Question));
        assert!(!WorkEdgeKind::Answers.admits(K::Answer, K::Card));
        assert!(WorkEdgeKind::OnBranch.admits(K::Card, K::Branch));
        assert!(!WorkEdgeKind::OnBranch.admits(K::Run, K::Branch));
        assert!(!WorkEdgeKind::OnBranch.admits(K::Card, K::Run));
        assert!(WorkEdgeKind::ChildOf.admits(K::Card, K::Card));
        assert!(!WorkEdgeKind::ChildOf.admits(K::Card, K::Run));
        assert!(!WorkEdgeKind::ChildOf.admits(K::Comment, K::Card));
        for to in [K::Card, K::Comment, K::Question, K::Answer, K::Outcome] {
            assert!(WorkEdgeKind::AttachedTo.admits(K::Attachment, to), "{to:?}");
        }
        for to in [K::Run, K::Branch, K::Attachment] {
            assert!(
                !WorkEdgeKind::AttachedTo.admits(K::Attachment, to),
                "{to:?}"
            );
        }
        assert!(!WorkEdgeKind::AttachedTo.admits(K::Comment, K::Card));
        assert!(!WorkEdgeKind::On.admits(K::Attachment, K::Card));
        for to in [K::Card, K::Comment, K::Question, K::Answer] {
            assert!(WorkEdgeKind::ReceiptOf.admits(K::Receipt, to), "{to:?}");
        }
        for to in [K::Run, K::Outcome, K::Branch, K::Attachment, K::Receipt] {
            assert!(!WorkEdgeKind::ReceiptOf.admits(K::Receipt, to), "{to:?}");
        }
        assert!(!WorkEdgeKind::ReceiptOf.admits(K::Comment, K::Card));
    }

    /// The joiner and the separator inside one part never make two triples
    /// read as one key.
    #[test]
    fn receipt_keys_cannot_collide() {
        let d = ReceiptStage::Delivered;
        assert_ne!(receipt_key("a.b", "c", d), receipt_key("a", "b.c", d));
        assert_ne!(receipt_key("a/b", "c", d), receipt_key("a%2Fb", "c", d));
        assert_ne!(
            receipt_key("a", "b", d),
            receipt_key("a", "b", ReceiptStage::Received)
        );
        assert!(!receipt_key("x/y/z", "o", d).contains('/'));
        assert_eq!(receipt_key("a", "b", d).matches('.').count(), 2);
    }

    #[test]
    fn project_owned_payload_survives_a_round_trip() {
        let row = row_of(
            WorkNodeKind::Card,
            serde_json::json!({
                "uuid":"00000000-0000-4000-8000-000000000001", "author":"developer",
                "body":"Terms", "title":"Glossary", "column":"ready", "project_owned":true
            }),
        );
        let card = decode(&row).expect("marked card");
        let bytes = encode(&card.id, &Payload::of(&card)).expect("stored card");
        assert!(bytes.contains(r#""project_owned":true"#), "{bytes}");
    }

    fn row_of(kind: WorkNodeKind, payload: serde_json::Value) -> Node {
        let artifact = ArtifactRef::new(WORK_ARTIFACT_ID, WORK_BRANCH).expect("artifact");
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact)
                    .segment(kind.segment())
                    .segment("k")
                    .build(),
                scope: Scope::Artifact(artifact),
                kind: kind.as_str().into(),
                name: "k".into(),
                locator: None,
                content: Some(payload.to_string()),
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::committed(1).expect("snapshot")),
            enrichment: None,
            position: None,
        }
    }

    /// A stored row no write here makes reads as corruption: recipients or a
    /// send time on a kind nobody is sent, a bad name, a receipt record on
    /// anything but a receipt, or a receipt its recipient did not write.
    #[test]
    fn a_stored_row_with_misplaced_or_bad_recipients_fails_decode() {
        let uuid = Uuid::new_v4();
        let at = "2026-10-07T12:00:00Z";
        let receipt = serde_json::json!({"to": "o", "stage": "delivered", "at": at});
        let bad = [
            (
                WorkNodeKind::Outcome,
                serde_json::json!({"uuid": uuid, "author": "a", "body": "b", "to": ["o"]}),
            ),
            (
                WorkNodeKind::Run,
                serde_json::json!({"uuid": uuid, "author": "a", "body": "b", "sent_at": at}),
            ),
            (
                WorkNodeKind::Comment,
                serde_json::json!({"uuid": uuid, "author": "a", "body": "b", "to": ["o", "o"]}),
            ),
            (
                WorkNodeKind::Comment,
                serde_json::json!({"uuid": uuid, "author": "a", "body": "b", "to": [" o"]}),
            ),
            (
                WorkNodeKind::Comment,
                serde_json::json!({"uuid": uuid, "author": "a", "body": "b", "sent_at": "today"}),
            ),
            (
                WorkNodeKind::Comment,
                serde_json::json!({"uuid": uuid, "author": "a", "body": "b", "receipt": receipt}),
            ),
            (
                WorkNodeKind::Receipt,
                serde_json::json!({"uuid": uuid, "author": "a", "body": "delivered", "receipt": receipt}),
            ),
            (
                WorkNodeKind::Receipt,
                serde_json::json!({"uuid": uuid, "author": "o", "body": "delivered"}),
            ),
        ];
        for (kind, payload) in bad {
            assert!(
                matches!(
                    decode(&row_of(kind, payload.clone())),
                    Err(WorkError::Corrupt { .. })
                ),
                "{kind:?} {payload}"
            );
        }
        let good = serde_json::json!({
            "uuid": uuid, "author": "a", "body": "b", "to": ["o"], "sent_at": at,
        });
        let read = decode(&row_of(WorkNodeKind::Comment, good)).expect("a well-formed item");
        assert_eq!(read.to, vec!["o".to_owned()]);
        assert_eq!(read.sent_at.as_deref(), Some(at));
        let old = serde_json::json!({"uuid": uuid, "author": "a", "body": "b"});
        let read = decode(&row_of(WorkNodeKind::Comment, old)).expect("an item from before");
        assert!(read.to.is_empty() && read.sent_at.is_none());
    }

    /// Links ride a card and every thread entry; links on any other kind, a
    /// key the text could not name, or one key twice, are rows no write here
    /// makes and read as corruption. A row from before links reads with none.
    #[test]
    fn a_stored_row_with_misplaced_or_bad_links_fails_decode() {
        let uuid = Uuid::new_v4();
        let person = |key: &str| {
            let id = Uuid::new_v4();
            serde_json::json!({"key": key, "target": {"kind": "person", "id": id}})
        };
        let payload = |links: serde_json::Value| {
            serde_json::json!({"uuid": uuid, "author": "a", "body": "b", "title": "t",
                               "links": links})
        };
        for kind in [
            WorkNodeKind::Card,
            WorkNodeKind::Comment,
            WorkNodeKind::Question,
            WorkNodeKind::Answer,
            WorkNodeKind::Outcome,
        ] {
            let read = decode(&row_of(kind, payload(serde_json::json!([person("r1")]))))
                .unwrap_or_else(|e| panic!("{kind:?} carries links: {e}"));
            assert_eq!(read.links.len(), 1, "{kind:?}");
        }
        for kind in [
            WorkNodeKind::Run,
            WorkNodeKind::Branch,
            WorkNodeKind::Column,
        ] {
            let refused = decode(&row_of(kind, payload(serde_json::json!([person("r1")]))));
            assert!(
                matches!(&refused, Err(WorkError::Corrupt { reason, .. })
                    if reason.contains("carries links")),
                "{kind:?}: {refused:?}"
            );
        }
        for (what, links) in [
            (
                "a key twice",
                serde_json::json!([person("r1"), person("r1")]),
            ),
            ("an empty key", serde_json::json!([person("")])),
            (
                "a key the text cannot name",
                serde_json::json!([person("r 1")]),
            ),
            (
                "a key too long",
                serde_json::json!([person(&"k".repeat(LINK_KEY_MAX_CHARS + 1))]),
            ),
            (
                "a person by name",
                serde_json::json!([{"key": "r1", "target": {"kind": "person", "id": "planner"}}]),
            ),
        ] {
            let refused = decode(&row_of(WorkNodeKind::Comment, payload(links)));
            assert!(
                matches!(refused, Err(WorkError::Corrupt { .. })),
                "{what}: {refused:?}"
            );
        }
        let old = serde_json::json!({"uuid": uuid, "author": "a", "body": "b"});
        let read = decode(&row_of(WorkNodeKind::Comment, old)).expect("a row from before links");
        assert!(read.links.is_empty());
    }

    /// A question keeps the terminal it was asked from; a question stored
    /// before terminals were kept reads with none; a terminal on any other
    /// kind, or a name the app never writes, reads as corruption.
    #[test]
    fn only_a_question_carries_a_terminal_and_an_old_one_reads_without() {
        let uuid = Uuid::new_v4();
        let name = "0b6f2d1e-58c4-4a57-9d3e-7f1c2a9b4e60.7";
        let asked = serde_json::json!({"uuid": uuid, "author": "a", "body": "b", "title": "t",
                                       "terminal": name});
        let read = decode(&row_of(WorkNodeKind::Question, asked)).expect("a question");
        assert_eq!(read.terminal.as_deref(), Some(name));
        let old = serde_json::json!({"uuid": uuid, "author": "a", "body": "b", "title": "t"});
        let read = decode(&row_of(WorkNodeKind::Question, old)).expect("a question from before");
        assert_eq!(read.terminal, None);
        for (kind, terminal) in [
            (WorkNodeKind::Comment, name),
            (WorkNodeKind::Card, name),
            (WorkNodeKind::Question, "a b"),
            (WorkNodeKind::Question, ""),
        ] {
            let payload = serde_json::json!({"uuid": uuid, "author": "a", "body": "b",
                                             "title": "t", "terminal": terminal});
            assert!(
                matches!(
                    decode(&row_of(kind, payload)),
                    Err(WorkError::Corrupt { .. })
                ),
                "{kind:?} {terminal:?}"
            );
        }
    }

    #[test]
    fn branch_keys_escape_the_separator_and_stay_distinct() {
        assert_eq!(branch_key("work/ka"), "work%2Fka");
        assert_ne!(branch_key("a/b"), branch_key("a%2Fb"));
        assert!(!branch_key("a/b/c").contains('/'));
    }

    /// The change a drift names comes back alone, for the person's words;
    /// a drift that names none exactly, or is no other writer's, gives none.
    #[test]
    fn drift_change_takes_back_only_an_exact_change() {
        assert_eq!(
            drift_change(&by_another("moved it to ready")),
            Some("moved it to ready")
        );
        assert_eq!(
            drift_change(&by_another("added to or removed from its thread")),
            Some("added to or removed from its thread")
        );
        assert_eq!(drift_change(&by_another(DRIFT_UNNAMED)), None);
        assert_eq!(drift_change("the column ready is being removed"), None);
        assert_eq!(drift_change("another writer moved it"), None);
    }

    /// A first draft saved after a card's delete read its thread and before
    /// the delete writes never stays open on the closed card: the delete is
    /// refused and the draft kept, and the next delete takes it. A save after
    /// the delete is refused.
    #[tokio::test]
    async fn a_first_draft_saved_inside_a_delete_never_outlives_its_card() {
        let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory_as(
            hylla_storage_sqlite::StoreRole::Work,
        )
        .await
        .expect("open");
        let work = WorkGraph::from_storage(Arc::new(storage))
            .await
            .expect("schema");
        let mut cascade = Cascade::new();
        cascade.push(
            hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML)
                .expect("limits definition"),
        );
        let limits = WorkLimits::resolve(&cascade).expect("limits");
        let columns = DeclaredColumns::new(["todo"]).expect("columns");
        let author = Author::new("orchestrator").expect("author");
        let card = |key: &str| NewCard {
            key: key.to_owned(),
            author: author.clone(),
            title: format!("card {key}"),
            column: "todo".to_owned(),
            body: "body".to_owned(),
            to: Vec::new(),
        };
        let words = DraftText {
            text: "typed while the card went".to_owned(),
            to: Vec::new(),
            links: Vec::new(),
        };
        let asked = NewQuestion {
            key: "why".to_owned(),
            author: author.clone(),
            title: "why".to_owned(),
            body: "why?".to_owned(),
            refs: Vec::new(),
            to: Vec::new(),
            terminal: None,
        };
        for answer in [false, true] {
            let made = work
                .create_card(card(&format!("race-{answer}")), &columns)
                .await
                .expect("card");
            let target = if answer {
                let mut ask = asked.clone();
                ask.key = format!("why-{answer}");
                let question = work.ask(&made.id, ask, &limits, &[]).await.expect("ask");
                DraftTarget::Answer {
                    card: made.id.clone(),
                    question: question.id,
                }
            } else {
                DraftTarget::Comment {
                    card: made.id.clone(),
                }
            };
            let made = work.node(&made.id).await.expect("read card");

            let plan = work.retire_read(&made, None).await.expect("read thread");
            let saved = work.draft_save(&target, words.clone(), None, &limits).await;
            let deleted = work.retire_land(&made, plan).await;
            let card_open = work.node(&made.id).await.is_ok();
            let draft_open = work.draft(&target).await.expect("read draft").is_some();
            assert!(
                card_open || !draft_open,
                "{target:?}: a draft outlived its card: {saved:?} / {deleted:?}"
            );
            assert!(saved.is_ok(), "{target:?}: the save lands: {saved:?}");
            assert!(
                matches!(deleted, Err(WorkError::Drift { .. })),
                "{target:?}: the delete that missed the save is refused: {deleted:?}"
            );

            work.delete_card(&made).await.expect("the next delete");
            assert_eq!(work.draft(&target).await.expect("read"), None, "{target:?}");
            let late = work.draft_save(&target, words.clone(), None, &limits).await;
            assert!(
                matches!(late, Err(DraftError::Gone)),
                "{target:?}: a save after the delete: {late:?}"
            );
            assert_eq!(work.draft(&target).await.expect("read"), None, "{target:?}");
        }
    }

    /// No public operation hands `advance` an illegal link today, so the
    /// check is driven directly: a future caller must meet it, not bypass it.
    #[tokio::test]
    async fn advance_refuses_an_illegal_link_and_writes_nothing() {
        let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory_as(
            hylla_storage_sqlite::StoreRole::Work,
        )
        .await
        .expect("open");
        let work = WorkGraph::from_storage(Arc::new(storage))
            .await
            .expect("schema");
        let node = |kind, key: &str| NewWorkNode {
            kind,
            key: key.to_owned(),
            author: Author::new("t").expect("author"),
            body: "b".to_owned(),
            to: Vec::new(),
        };
        let card = work
            .create(node(WorkNodeKind::Card, "c"), &[])
            .await
            .expect("card");
        let run = work
            .create(node(WorkNodeKind::Run, "r"), &[])
            .await
            .expect("run");
        let refused = work
            .advance(&card, &[(WorkEdgeKind::OnBranch, run.id.clone())], |n| {
                n.body = "moved".to_owned();
            })
            .await;
        assert!(
            matches!(
                refused,
                Err(WorkError::IllegalEdge {
                    edge: WorkEdgeKind::OnBranch,
                    from: WorkNodeKind::Card,
                    to: WorkNodeKind::Run,
                })
            ),
            "{refused:?}"
        );
        assert_eq!(work.history(&card.id).await.expect("history").len(), 1);
        assert!(work.edges_from(&card.id).await.expect("edges").is_empty());
    }

    /// The history's pin of the largest number reads every version of one
    /// card, oldest first: each closed where the next opens, the last one HEAD.
    #[tokio::test]
    async fn history_reads_every_version_with_the_last_at_head() {
        let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory_as(
            hylla_storage_sqlite::StoreRole::Work,
        )
        .await
        .expect("open");
        let work = WorkGraph::from_storage(Arc::new(storage))
            .await
            .expect("schema");
        let mut current = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Card,
                    key: "c".to_owned(),
                    author: Author::new("t").expect("author"),
                    body: "first".to_owned(),
                    to: Vec::new(),
                },
                &[],
            )
            .await
            .expect("card");
        for body in ["second", "third"] {
            current = work
                .advance(&current, &[], |n| body.clone_into(&mut n.body))
                .await
                .expect("edit");
        }

        let history = work.history(&current.id).await.expect("history");
        let bodies: Vec<&str> = history.iter().map(|v| v.node.body.as_str()).collect();
        assert_eq!(bodies, ["first", "second", "third"]);
        for (index, pair) in history.windows(2).enumerate() {
            assert_eq!(
                pair[0].window.snapshot_end,
                Some(pair[1].window.snapshot_start),
                "version {index} closes where the next opens"
            );
        }
        let head = work.node_version(&current.id).await.expect("head");
        assert_eq!(history.last().map(|v| v.window), Some(head.window));
        assert!(head.window.is_open(), "the last version is HEAD");
    }

    fn path_ref(p: &str) -> Result<CorpusRef, WorkError> {
        CorpusRef::new("hylla", "main", CorpusTarget::PathId(p.into()))
    }

    #[test]
    fn a_path_ref_with_a_dot_dot_segment_is_refused() {
        for bad in ["hylla@main/../x", "hylla@main/a/..", "hylla@main/a/../b"] {
            assert!(
                matches!(path_ref(bad), Err(WorkError::InvalidRef { .. })),
                "{bad}"
            );
        }
    }

    #[test]
    fn a_path_ref_with_an_empty_segment_is_refused() {
        for bad in ["hylla@main//x", "hylla@main/a//b", "hylla@main/a/"] {
            assert!(
                matches!(path_ref(bad), Err(WorkError::InvalidRef { .. })),
                "{bad}"
            );
        }
    }

    #[test]
    fn a_bare_root_path_ref_is_refused() {
        assert!(matches!(
            path_ref("hylla@main"),
            Err(WorkError::InvalidRef { .. })
        ));
    }

    fn limits() -> WorkLimits {
        WorkLimits {
            title_max_chars: 10,
            body_max_chars: 20,
            key_max_chars: 5,
        }
    }

    #[test]
    fn a_title_that_is_not_one_plain_line_is_refused_per_class() {
        let cases: [(&str, &str); 12] = [
            ("a\nb", "control character"),
            ("a\rb", "control character"),
            ("a\0b", "control character"),
            ("a\u{0B}b", "control character"),
            ("a\u{0C}b", "control character"),
            ("a\u{1B}b", "control character"),
            ("a\u{85}b", "control character"),
            ("a\u{2028}b", "line or paragraph separator"),
            ("a\u{2029}b", "line or paragraph separator"),
            ("a\u{202E}b", "bidi control"),
            ("a\u{2067}b", "bidi control"),
            (" ab", "leading or trailing whitespace"),
        ];
        for (title, reason) in cases {
            match limits().check_title(title) {
                Err(WorkError::BadTitle { reason: got }) => assert_eq!(got, reason, "{title:?}"),
                other => panic!("{title:?}: {other:?}"),
            }
        }
        assert!(matches!(
            limits().check_title("ab "),
            Err(WorkError::BadTitle { .. })
        ));
        assert!(matches!(
            limits().check_title("  "),
            Err(WorkError::EmptyTitle)
        ));
        assert!(limits().check_title("plain one").is_ok());
    }

    #[test]
    fn a_field_over_its_declared_limit_is_refused_naming_the_limit() {
        let err = limits().check_title("elevenchars").unwrap_err();
        assert!(
            matches!(
                err,
                WorkError::TooLong {
                    field: "title",
                    chars: 11,
                    max: 10
                }
            ),
            "{err:?}"
        );
        assert!(err.to_string().contains("limit is 10"), "{err}");
        assert!(limits().check_title("tencharsxx").is_ok());
        assert!(matches!(
            limits().check_body("body", &"x".repeat(21)),
            Err(WorkError::TooLong { max: 20, .. })
        ));
        assert!(matches!(
            limits().check_key("sixchr"),
            Err(WorkError::TooLong {
                field: "key",
                max: 5,
                ..
            })
        ));
        // Characters, not bytes: five two-byte characters fit a limit of five.
        assert!(limits().check_key("ééééé").is_ok());
    }

    #[test]
    fn an_empty_body_is_refused() {
        for body in ["", "  \n"] {
            assert!(
                matches!(
                    limits().check_body("body", body),
                    Err(WorkError::EmptyBody { field: "body" })
                ),
                "{body:?}"
            );
        }
    }

    /// A card's question about itself hangs on it and names it as its cause;
    /// it is the card's open question until answered, and one arrival asks once.
    #[tokio::test]
    async fn a_card_asks_about_itself_once_per_arrival_until_answered() {
        let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory_as(
            hylla_storage_sqlite::StoreRole::Work,
        )
        .await
        .expect("open");
        let work = WorkGraph::from_storage(Arc::new(storage))
            .await
            .expect("schema");
        let author = || Author::new("orch").expect("author");
        let columns = DeclaredColumns::new(["todo", "ask"]).expect("columns");
        let card = work
            .create_card(
                NewCard {
                    key: "c".into(),
                    author: author(),
                    title: "Pick one".into(),
                    column: "todo".into(),
                    body: String::new(),
                    to: Vec::new(),
                },
                &columns,
            )
            .await
            .expect("card");
        assert_eq!(work.open_card_question(&card.id).await.expect("read"), None);
        let other = work
            .ask(
                &card.id,
                NewQuestion {
                    key: "q-plain".into(),
                    author: author(),
                    title: "plain".into(),
                    body: "b".into(),
                    refs: Vec::new(),
                    to: Vec::new(),
                    terminal: None,
                },
                &limits(),
                &[],
            )
            .await
            .expect("a plain question");
        assert_eq!(
            work.open_card_question(&card.id).await.expect("read"),
            None,
            "a question asked ON the card is not the card's own"
        );

        let moved = work
            .move_card(&card, author(), "ask", &columns)
            .await
            .expect("move");
        let asked = work
            .ask_about_card(&moved, author(), &limits(), None)
            .await
            .expect("ask");
        assert_eq!(asked.title.as_deref(), Some("Pick one"));
        assert_eq!(asked.body, "Pick one", "no text: the title is the ask");
        let edges = work.edges_from(&asked.id).await.expect("edges");
        assert!(edges.contains(&WorkEdge {
            from: asked.id.clone(),
            kind: WorkEdgeKind::CausedBy,
            to: card.id.clone(),
        }));
        assert_eq!(
            work.open_card_question(&card.id).await.expect("read"),
            Some(asked.id.clone())
        );
        assert!(matches!(
            work.ask_about_card(&moved, author(), &limits(), None).await,
            Err(WorkError::AlreadyExists { .. })
        ));

        assert_eq!(
            work.raised_card_question(&card.id).await.expect("read"),
            Some(asked.id.clone()),
            "an open question is the card's raised one"
        );

        work.answer(&asked, author(), "done").await.expect("answer");
        assert_eq!(work.open_card_question(&card.id).await.expect("read"), None);
        assert_eq!(
            work.raised_card_question(&card.id).await.expect("read"),
            Some(asked.id.clone()),
            "an answered question is still the card's raised one"
        );
        assert_ne!(other.id, asked.id);

        let never = work
            .create_card(
                NewCard {
                    key: "never".into(),
                    author: author(),
                    title: "Never asked".into(),
                    column: "todo".into(),
                    body: String::new(),
                    to: Vec::new(),
                },
                &columns,
            )
            .await
            .expect("card");
        assert_eq!(
            work.open_card_question(&never.id).await.expect("read"),
            None
        );
        assert_eq!(
            work.raised_card_question(&never.id).await.expect("read"),
            None
        );
    }

    #[tokio::test]
    async fn a_dot_or_control_key_is_refused() {
        let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory_as(
            hylla_storage_sqlite::StoreRole::Work,
        )
        .await
        .expect("open");
        let work = WorkGraph::from_storage(Arc::new(storage))
            .await
            .expect("schema");
        for key in [".", "..", "a\u{7}b", "a\u{1B}"] {
            assert!(
                matches!(
                    work.id_for(WorkNodeKind::Card, key),
                    Err(WorkError::InvalidKey { .. })
                ),
                "{key:?}"
            );
        }
        assert!(work.id_for(WorkNodeKind::Card, "a.b").is_ok());
    }

    #[test]
    fn a_corpus_ref_must_name_one_node_inside_its_artifact() {
        let path = |p: &str| CorpusRef::new("hylla", "main", CorpusTarget::PathId(p.into()));
        assert!(path("hylla@main/a.rs/f").is_ok());
        assert!(
            path("hylla@main/a.rs/f..g").is_ok(),
            "`..` inside a name is a name"
        );
        for bad in [
            "other@main/a.rs",
            "hylla@mainline/a.rs",
            "hylla@main-x",
            "",
            "hylla@main",
            "hylla@main/",
        ] {
            assert!(
                matches!(path(bad), Err(WorkError::InvalidRef { .. })),
                "{bad}"
            );
        }
        let nil = CorpusRef::new("hylla", "main", CorpusTarget::Uuid(Uuid::nil()));
        assert!(matches!(nil, Err(WorkError::InvalidRef { .. })), "{nil:?}");
        let padded = CorpusRef::new(" hylla", "main", CorpusTarget::Uuid(Uuid::new_v4()));
        assert!(
            matches!(padded, Err(WorkError::InvalidRef { .. })),
            "{padded:?}"
        );
        let work = CorpusRef::new(
            WORK_ARTIFACT_ID,
            WORK_BRANCH,
            CorpusTarget::PathId(format!("{WORK_ARTIFACT_ID}@{WORK_BRANCH}/card/c")),
        );
        assert!(
            matches!(work, Err(WorkError::InvalidRef { .. })),
            "{work:?}"
        );
    }

    /// A stored ref that no longer validates reads as corruption, never as a
    /// silently accepted pointer.
    #[test]
    fn a_stored_malformed_ref_fails_decode() {
        let body = serde_json::json!({
            "uuid": Uuid::new_v4(), "author": "a", "body": "b",
            "refs": [{"artifact_id": "hylla", "branch": "main"}],
        });
        let artifact = ArtifactRef::new(WORK_ARTIFACT_ID, WORK_BRANCH).expect("artifact");
        let node = Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact)
                    .segment("question")
                    .segment("q")
                    .build(),
                scope: Scope::Artifact(artifact),
                kind: WorkNodeKind::Question.as_str().into(),
                name: "q".into(),
                locator: None,
                content: Some(body.to_string()),
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::committed(1).expect("snapshot")),
            enrichment: None,
            position: None,
        };
        assert!(matches!(decode(&node), Err(WorkError::Corrupt { .. })));
    }

    #[test]
    fn tokens_round_trip() {
        for k in WorkNodeKind::ALL {
            assert_eq!(WorkNodeKind::from_token(k.as_str()), Some(k));
        }
        for k in WorkEdgeKind::ALL {
            assert_eq!(WorkEdgeKind::from_token(k.as_str()), Some(k));
        }
    }
}
