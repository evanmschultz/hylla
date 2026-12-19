//! The person writes on the board: a new card, or a comment on one, each with
//! the files they added in the composer.
//!
//! Every check that can refuse runs before anything is written, files
//! included, so a refused card or comment leaves no node and no attachment.
//! Each file the person added is recorded as trusted: they chose it. The
//! composer names the card or comment with a key of its own, so a send that
//! got no reply and is sent again is refused as already saved rather than
//! saved twice.

use hylla_settings::{SettingsDb, SettingsError};
use hylla_storage::StorageError;
use hylla_work::{
    AddressError, Author, CopyOf, DEVELOPER, EntryMeta, ItemLinks, LineRange, NewAttachment,
    NewCard, NewLink, NewLinkTarget, NewWorkNode, Reader, Sight, Subject, WorkError, WorkGraph,
    WorkNode, WorkNodeKind,
};

use crate::attachment_save::{
    self, AttachmentSaveError, AttachmentSaveRefusal, attachment_save_refusal,
};
use crate::dto::{
    CardCommentRequest, CardCreateRequest, CardWriteOutcome, LinkRequest, LinkRequestTarget,
    MarkupCopy, MarkupOriginal, NotHeld,
};
use crate::work_board::{
    KanbanBoardError, card_writers_of, default_recipients, file_of, trust_own_file,
};

/// Why a card or a comment was not written. Every refusal names what it
/// refused; none leaves a node behind.
#[derive(Debug, thiserror::Error)]
pub enum CardWriteError {
    /// A comment with no words.
    #[error("a comment must not be blank")]
    BlankText,
    /// The column asked for is not one the board declares.
    #[error("{column:?} is not a column on this board")]
    UndeclaredColumn {
        /// The column as given.
        column: String,
    },
    /// The column is still declared, but a removal marked it: one running,
    /// or one that stopped before it finished.
    #[error("{}", WorkError::ColumnGoing { column: column.clone() })]
    ColumnGoing {
        /// The column as given.
        column: String,
    },
    /// The id names no card on the board.
    #[error("no card {card_id:?} in work.db")]
    NotACard {
        /// The id as given.
        card_id: String,
    },
    /// The key was used before: this card or comment is already saved.
    #[error("{what} {key:?} is already saved")]
    AlreadySaved {
        /// `card` or `comment`.
        what: &'static str,
        /// The key as given.
        key: String,
        /// The node saved under the key.
        node_id: String,
    },
    /// A file was refused, before anything was written.
    #[error(transparent)]
    Attachment(Box<AttachmentSaveError>),
    /// Reading the declared columns failed.
    #[error(transparent)]
    Board(#[from] KanbanBoardError),
    /// Recording a file as trusted failed.
    #[error(transparent)]
    Settings(#[from] SettingsError),
    /// Work-graph failure, a refused title or key included.
    #[error(transparent)]
    Work(#[from] WorkError),
    /// The recipients picked were refused, before anything was written.
    #[error(transparent)]
    Recipients(#[from] RecipientError),
    /// A link names nothing Hylla can link, before anything was written.
    #[error("link {key:?}: {reason}")]
    BadLink {
        /// The link's key.
        key: String,
        /// Why.
        reason: String,
    },
}

impl From<AttachmentSaveError> for CardWriteError {
    fn from(e: AttachmentSaveError) -> Self {
        Self::Attachment(Box::new(e))
    }
}

/// Why the recipients picked for a card, comment or answer were refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RecipientError {
    /// No one was picked: an item addressed to no one reaches no one.
    #[error("no recipient was picked, so it would reach no one")]
    NoneChosen,
    /// A name was picked twice, which would send it twice.
    #[error("recipient {name:?} is picked more than once")]
    Repeated {
        /// The name picked twice.
        name: String,
    },
    /// The person picked themself.
    #[error("recipient {name:?} is the person writing it")]
    ToSelf {
        /// The person's own name.
        name: String,
    },
    /// Picked names no session or person on the board has, so nothing would
    /// ever read them.
    #[error("no session or person on this board is called {}", names.join(", "))]
    Unknown {
        /// Every such name as given, in the order picked.
        names: Vec<String>,
    },
    /// Picked names whose agents are not running now, so nothing was sent.
    #[error("{}", AddressError::NotAlive { names: names.clone() })]
    NotAlive {
        /// Every such name as given, in the order picked.
        names: Vec<String>,
    },
}

impl From<AddressError> for RecipientError {
    fn from(e: AddressError) -> Self {
        match e {
            AddressError::Unknown { names } => Self::Unknown { names },
            AddressError::Repeated { name } => Self::Repeated { name },
            AddressError::ToSelf { name } => Self::ToSelf { name },
            AddressError::NotAlive { names } => Self::NotAlive { names },
        }
    }
}

/// Every name, in words: "a", "a or b", "a, b or c".
fn either_of(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} or {last}", rest.join(", ")),
    }
}

/// Every name, in words, with its verb: "a is", "a and b are".
fn names_are(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => format!("{one} is"),
        [rest @ .., last] => format!("{} and {last} are", rest.join(", ")),
    }
}

/// `e` in words the person writing can act on.
#[must_use]
pub fn recipient_refusal(e: &RecipientError) -> AttachmentSaveRefusal {
    let error = match e {
        RecipientError::NoneChosen => "Pick who gets this.".to_owned(),
        RecipientError::Repeated { name } => format!("{name} is picked twice. Remove one."),
        RecipientError::ToSelf { name } => {
            format!("You cannot send this to yourself. Remove {name}.")
        }
        RecipientError::Unknown { names } => format!(
            "No one here is called {}. Pick from the list.",
            either_of(names)
        ),
        RecipientError::NotAlive { names } => format!(
            "{} not running now, so nothing was sent. Send again when they are back, or pick someone else.",
            names_are(names)
        ),
    };
    AttachmentSaveRefusal {
        error,
        detail: Some(e.to_string()),
        choose_folder_for: None,
        open_folder: None,
        choose_project: false,
        ..Default::default()
    }
}

/// Everyone a write on `card_id` (a new card when `None`) may reach besides
/// the sessions that bound a board name: the person, the declared default
/// recipients, and everyone who has written on the card, read through the
/// same [`card_writers`](crate::work_board::card_writers) the screen shows,
/// so Respond and Respond all always reach who they name.
///
/// # Errors
/// A malformed `board.recipients` row, or a board read failure.
pub(crate) async fn known_others(
    work: &WorkGraph,
    settings: &SettingsDb,
    card_id: Option<&str>,
) -> Result<Vec<String>, KanbanBoardError> {
    let mut names = vec![DEVELOPER.to_owned()];
    names.extend(default_recipients(settings).await?);
    if let Some(card_id) = card_id {
        names.extend(card_writers_of(work, card_id).await?);
    }
    Ok(names)
}

/// Who an item on `card` (a new card when `None`) goes to when its client
/// names no one: what the composer holds before the person changes it
/// (`defaultRecipients` and `replyRecipients` in
/// `app/src/features/kanban/recipients.ts`). That is `asker` first when it is
/// a reply, then the declared default recipients less any `card` took off,
/// each by its current name, once, and never `person`. The result is
/// checked with [`hylla_work::SendTerms::unpicked`]: a default that ran and is
/// not running now is left out and the sender is told, one with no lock file
/// is sent to, and a board whose defaults leave no one refuses rather than
/// reaching no one.
///
/// # Errors
/// A malformed `board.recipients` or `board.aliases` row, a settings read
/// failure, or a work-graph read failure.
pub(crate) async fn unpicked_recipients(
    work: &WorkGraph,
    settings: &SettingsDb,
    person: &Author,
    asker: Option<&str>,
    card: Option<&WorkNode>,
) -> Result<Vec<String>, KanbanBoardError> {
    let off = match card {
        Some(card) => work.taken_off(card, &settings.board_names().await?).await?,
        None => Vec::new(),
    };
    Ok(
        hylla_work::settings_request::declared_recipients(settings, person.as_str(), asker, &off)
            .await?,
    )
}

/// Whom a write by `person` on `card_id` (a new card when `None`) goes to,
/// and what the sender is told about it.
pub(crate) struct Reached {
    /// The current names it is stored for.
    pub(crate) to: Vec<String>,
    /// What the sender is told beside the write; `None` when nothing.
    pub(crate) not_held: Option<NotHeld>,
}

/// Whom a write by `person` on `card_id` (a new card when `None`) goes to:
/// each of `picked`, and nothing read out of the text, as
/// [`hylla_work::address_message`] rules it under `terms`, with the
/// board-name locks in `sessions` read by [`hylla_work::send_locks`]. Every
/// name must be a bound session, the person, a declared default or a writer
/// on the card, through its aliases.
///
/// # Errors
/// [`RecipientError`] for the refused names, or
/// [`RecipientError::NoneChosen`] when it would reach no one; a board or
/// settings read failure.
pub(crate) async fn addressed<E>(
    work: &WorkGraph,
    settings: &SettingsDb,
    sessions: Option<&std::path::Path>,
    person: &Author,
    card_id: Option<&str>,
    picked: &[String],
    terms: hylla_work::SendTerms<'_>,
) -> Result<Reached, E>
where
    E: From<KanbanBoardError> + From<RecipientError>,
{
    let names = settings
        .board_names()
        .await
        .map_err(KanbanBoardError::from)?;
    let others = known_others(work, settings, card_id).await?;
    let sent = hylla_work::address_message(
        &names,
        &others,
        person.as_str(),
        picked,
        terms,
        hylla_work::send_locks(sessions),
    )
    .map_err(RecipientError::from)?;
    if sent.to.is_empty() {
        return Err(RecipientError::NoneChosen.into());
    }
    if let Some(why) = &sent.unread {
        tracing::warn!(
            ?why,
            "who runs under the names written to could not be read"
        );
    }
    Ok(Reached {
        not_held: told(&sent),
        to: sent.to,
    })
}

/// What `sent` tells the sender, as [`hylla_work::Addressed::told`] says it.
fn told(sent: &hylla_work::Addressed) -> Option<NotHeld> {
    sent.told().map(|(names, note)| NotHeld { names, note })
}

/// `e` in words the person writing can act on, with the full text behind
/// "More" where there is more to say.
#[must_use]
pub fn card_write_refusal(e: &CardWriteError) -> AttachmentSaveRefusal {
    let words = |error: &str, detail: Option<String>| AttachmentSaveRefusal {
        error: error.to_owned(),
        detail,
        choose_folder_for: None,
        open_folder: None,
        choose_project: false,
        ..Default::default()
    };
    match e {
        CardWriteError::BlankText => words("Write something first.", None),
        CardWriteError::UndeclaredColumn { .. } => words(
            "That column is not on this board. Pick another.",
            Some(e.to_string()),
        ),
        CardWriteError::ColumnGoing { column } => words(
            &format!(
                "The column {column} is being removed, or its removal was interrupted, so nothing was saved. If no removal is running, remove the column again to finish it, or pick another column."
            ),
            Some(e.to_string()),
        ),
        CardWriteError::NotACard { .. } => words(
            "This card is no longer on the board, so nothing was saved.",
            Some(e.to_string()),
        ),
        CardWriteError::AlreadySaved { node_id, .. } => AttachmentSaveRefusal {
            already_saved: true,
            node_id: Some(node_id.clone()),
            ..words(
                "This was already saved. Check the board before sending it again.",
                None,
            )
        },
        CardWriteError::Attachment(inner) => attachment_save_refusal(inner),
        CardWriteError::Recipients(inner) => recipient_refusal(inner),
        CardWriteError::Work(WorkError::EmptyTitle) => words("Give the card a title.", None),
        CardWriteError::Work(WorkError::BadTitle { reason }) => words(
            "The title must be one line of plain text.",
            Some(format!("The title {reason}.")),
        ),
        CardWriteError::Work(
            WorkError::CopyOfElsewhere { .. } | WorkError::UnknownAttachment { .. },
        ) => words(
            "The file you marked up is no longer on this card, so nothing was saved.",
            Some(e.to_string()),
        ),
        CardWriteError::Work(WorkError::CopyIsOriginal { .. }) => words(
            "The marked copy is the original file. Mark up a copy, then send it.",
            Some(e.to_string()),
        ),
        CardWriteError::Settings(SettingsError::UnknownBoardDeclaration { .. }) => words(
            "That label is not on this board. Pick another.",
            Some(e.to_string()),
        ),
        CardWriteError::BadLink { .. } => words(
            "A link in this text points at nothing Hylla can link. Pick it again.",
            Some(e.to_string()),
        ),
        CardWriteError::Work(WorkError::Link(link @ hylla_work::LinkError::Mismatch(_))) => {
            words(&link.to_string(), None)
        }
        CardWriteError::Work(WorkError::Link(link)) => link_refusal(link, e),
        // A file picked or named may have gone, or be refused, since it was
        // offered: the words name the file's fault, not a failed save.
        CardWriteError::Work(WorkError::AttachmentPath { reason, .. }) => words(
            &format!("Hylla cannot use this file: {reason}."),
            Some(e.to_string()),
        ),
        CardWriteError::Board(_) | CardWriteError::Settings(_) | CardWriteError::Work(_) => {
            words("Hylla could not save this.", Some(e.to_string()))
        }
    }
}

/// A refused link in words the person writing can act on; the full text is
/// behind "More".
fn link_refusal(link: &hylla_work::LinkError, e: &CardWriteError) -> AttachmentSaveRefusal {
    use hylla_work::LinkError as L;
    let error = match link {
        L::NotOnCard { .. } => {
            "Only someone on this card, or someone this goes to, can be mentioned. Nothing was sent."
        }
        L::LinesOutOfRange { .. } | L::LinesPastPin { .. } | L::BadLines { .. } => {
            "Those lines are not all in the file. Pick the lines again."
        }
        L::LfsPointer { .. } => "Stored with Git LFS: Hylla can't pin its lines.",
        // Says what to do now with what the person has: no control picks a
        // branch here.
        L::NoBranch { .. } => "This folder isn't on a branch. Switch to a branch, then link again.",
        L::BadKey { .. } | L::DuplicateKey { .. } | L::WrongTarget { .. } => {
            "A link in this text points at nothing Hylla can link. Pick it again."
        }
        _ => "Hylla could not link this file. Select More to see why.",
    };
    AttachmentSaveRefusal {
        error: error.to_owned(),
        detail: Some(e.to_string()),
        choose_folder_for: None,
        open_folder: None,
        choose_project: false,
        ..Default::default()
    }
}

/// Person resolution can mint a board identity. Ask the writer before that happens.
pub(crate) async fn check_mentions(
    settings: &SettingsDb,
    author: &Author,
    text: &str,
    links: &[LinkRequest],
) -> Result<(), WorkError> {
    let mut people = links
        .iter()
        .filter_map(|l| match &l.target {
            LinkRequestTarget::Person { name, .. } => Some(name.as_str()),
            _ => None,
        })
        .peekable();
    if people.peek().is_none() {
        return Ok(());
    }
    let names = settings
        .board_names()
        .await
        .map_err(|source| WorkError::AuthorId {
            name: author.as_str().into(),
            source: Box::new(source),
        })?;
    // A known id cannot be minted. Let the core compare the fully resolved
    // list so resending unchanged links does not force a repair.
    if people.any(|name| names.id_of(name).is_none()) {
        author
            .enforce_link_text(
                Some(settings),
                hylla_work::check_link_text(None, text, links.iter().map(|l| l.key.as_str())),
            )
            .await?;
    }
    Ok(())
}

/// The links a person's item on `card` (`None` for a new card) makes, made
/// ready for its write: each file is pinned where it lies, or copied in when
/// it is outside the open project, never a duplicate. A file whose bytes a copy
/// on the card, or one made for an earlier link of this item, already holds
/// reuses that copy. Answers the links and every copy made, which the caller
/// removes when the write does not land; a refusal here removes them itself.
///
/// With no project open, a file's own folder stands for its project, so a
/// file in a repository is pinned to that repository's commit.
///
/// # Errors
/// [`CardWriteError::BadLink`] for an id that does not parse; every refusal
/// pinning or copying a file makes, each before anything is written.
pub(crate) async fn item_links(
    work: &WorkGraph,
    settings: &SettingsDb,
    card: Option<&hylla_model::NodeId>,
    links: Vec<LinkRequest>,
) -> Result<(ItemLinks, Vec<std::path::PathBuf>), CardWriteError> {
    let mut copies = Vec::new();
    match resolve_item_links(work, settings, card, links, &mut copies).await {
        Ok(links) => Ok((links, copies)),
        Err(e) => {
            remove_copies(&copies);
            Err(e)
        }
    }
}

/// [`item_links`], noting in `copies` each copy as it is made, so a refusal
/// part way leaves the caller every copy to remove.
async fn resolve_item_links(
    work: &WorkGraph,
    settings: &SettingsDb,
    card: Option<&hylla_model::NodeId>,
    links: Vec<LinkRequest>,
    copies: &mut Vec<std::path::PathBuf>,
) -> Result<ItemLinks, CardWriteError> {
    if links.is_empty() {
        return Ok(ItemLinks::none());
    }
    let names = settings.board_names().await?;
    let project = attachment_save::open_project(work, settings).await?.project;
    let mut reusable: Vec<hylla_work::AttachmentFile> = match card {
        Some(card) => work
            .card_files(card)
            .await?
            .into_iter()
            .filter_map(|node| node.attachment)
            .collect(),
        None => Vec::new(),
    };
    // Every target passes the one access check, keyed on the person writing,
    // before it is resolved.
    let sight = Sight::of(Reader::Person, &hylla_work::board_columns(settings).await?);
    // Only the cards and entries the links name are read for that check. An id
    // that does not parse is refused in its turn below.
    let (mut cards, mut entries) = (Vec::new(), Vec::new());
    for LinkRequest { target, .. } in &links {
        match target {
            LinkRequestTarget::Card { id, .. } => cards.extend(crate::parse_node_id(id).ok()),
            LinkRequestTarget::Comment { id } => entries.extend(crate::parse_node_id(id).ok()),
            LinkRequestTarget::Person { .. } | LinkRequestTarget::File { .. } => {}
        }
    }
    let subjects: Vec<Subject<'_>> = cards
        .iter()
        .map(Subject::Card)
        .chain(entries.iter().map(Subject::Entry))
        .collect();
    let head = work
        .sight_head_at(&subjects, work.high_water().await?)
        .await?;
    let mut made = Vec::new();
    for LinkRequest { key, target } in links {
        let bad = |reason: String| CardWriteError::BadLink {
            key: key.clone(),
            reason,
        };
        let node = |id: &str| {
            crate::parse_node_id(id).map_err(|e| bad(format!("{id:?} is not a node id: {e}")))
        };
        // Said as an id that names nothing, so a refusal shows nothing of
        // what the writer may not see.
        let seen = |subject: Subject<'_>, id: &str| -> Result<(), CardWriteError> {
            if sight.sees_in(&head, None, subject)? {
                Ok(())
            } else {
                Err(bad(format!("nothing on the board has the id {id:?}")))
            }
        };
        let target = match target {
            // A title sent with the link is the screen's copy, never stored.
            LinkRequestTarget::Card { id, title: _ } => {
                let card = node(&id)?;
                seen(Subject::Card(&card), &id)?;
                NewLinkTarget::Card(card)
            }
            LinkRequestTarget::Comment { id } => {
                let entry = node(&id)?;
                seen(Subject::Entry(&entry), &id)?;
                NewLinkTarget::Comment(entry)
            }
            LinkRequestTarget::Person { name, id } => {
                seen(Subject::Person, &name)?;
                let found = hylla_work::mention_id(settings, &names, &name)
                    .await?
                    .ok_or_else(|| bad(format!("no one on this board is called {name:?}")))?;
                if let Some(given) = id {
                    match NewLinkTarget::person(&given).map_err(|e| bad(e.to_string()))? {
                        NewLinkTarget::Person(same) if same == found => {}
                        _ => {
                            return Err(bad(format!(
                                "{name:?} writes under {found}, not {given}; pick them again"
                            )));
                        }
                    }
                }
                NewLinkTarget::Person(found)
            }
            LinkRequestTarget::File {
                path,
                lines,
                branch,
            } => {
                seen(Subject::ProjectFile, &path)?;
                let lines = lines
                    .map(|l| LineRange::new(l.start, l.end))
                    .transpose()
                    .map_err(WorkError::Link)?;
                let dir = project_of(project.as_deref(), &path).map_err(bad)?;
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
                .map_err(link_file_refused)?;
                if pinned.made_copy {
                    copies.push(std::path::PathBuf::from(pinned.file.path()));
                    reusable.push(pinned.file.clone());
                }
                NewLinkTarget::File {
                    pinned: Box::new(pinned),
                    lines,
                }
            }
        };
        made.push(NewLink { key, target });
    }
    // Read again: a mention may have made the id its person writes under.
    let names = settings.board_names().await?;
    Ok(ItemLinks { links: made, names })
}

/// The folder a linked file's project is judged from: the open project, or,
/// with none open, the file's own folder.
fn project_of(open: Option<&str>, path: &str) -> Result<String, String> {
    match open {
        Some(project) => Ok(project.to_owned()),
        None => std::path::Path::new(path)
            .parent()
            .and_then(|p| p.to_str())
            .map(str::to_owned)
            .ok_or_else(|| format!("{path:?} has no folder")),
    }
}

fn link_file_refused(e: hylla_work::new_file::NewFileError) -> CardWriteError {
    match e {
        hylla_work::new_file::NewFileError::Work(w) => CardWriteError::Work(w),
        other => AttachmentSaveError::from(other).into(),
    }
}

/// What linking a file would pin, as the line chooser shows it before the
/// person picks lines, so it can say first what the link will and will not
/// hold. Nothing is written.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LinkProbe {
    /// The file's name.
    pub file_name: String,
    /// Committed, untracked in the project, or outside it and so to be
    /// copied in.
    pub place: hylla_work::FilePlace,
    /// How many lines the bytes the link would pin hold.
    pub lines: u64,
    /// The commit it would be pinned to; absent for a file pinned by its
    /// bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// The branch "changed since" would compare with; absent for a file
    /// pinned by its bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// The folder's `HEAD` is on no branch, so `branch` is the one the
    /// request named.
    pub branch_is_fallback: bool,
    /// The file has edits its commit does not hold, which the link leaves
    /// out.
    pub uncommitted_edits: bool,
}

/// What linking the file `request` names would pin: see [`LinkProbe`].
///
/// # Errors
/// Every refusal a link to the file would meet, the copy's own write aside.
pub async fn link_probe(
    work: &WorkGraph,
    settings: &SettingsDb,
    request: crate::dto::LinkProbeRequest,
) -> Result<LinkProbe, CardWriteError> {
    let project = attachment_save::open_project(work, settings).await?.project;
    let dir = project_of(project.as_deref(), &request.path).map_err(|reason| {
        CardWriteError::BadLink {
            key: String::new(),
            reason,
        }
    })?;
    let pinned = hylla_work::probe_link(
        work,
        settings,
        &dir,
        &request.path,
        request.branch.as_deref(),
    )
    .await
    .map_err(link_file_refused)?;
    let (commit, branch) = match pinned.file.pinned() {
        Some(hylla_work::LinkPin::Git { commit, branch, .. }) => {
            (Some(commit.clone()), Some(branch.clone()))
        }
        _ => (None, None),
    };
    Ok(LinkProbe {
        file_name: std::path::Path::new(pinned.file.path())
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_owned(),
        place: pinned.place,
        lines: pinned.lines,
        commit,
        branch,
        branch_is_fallback: pinned.branch_is_fallback,
        uncommitted_edits: pinned.uncommitted_edits,
    })
}

/// Removes the copies made for links of a write that did not land.
pub(crate) fn remove_copies(copies: &[std::path::PathBuf]) {
    for copy in copies {
        if let Err(e) = hylla_work::new_file::remove_written(copy) {
            tracing::warn!(path = %copy.display(), "a copy made for a link was left behind: {e}");
        }
    }
}

/// Makes the card `request` describes, as `author`, with its files attached
/// to it. Nothing is written when the column is not declared, the title is
/// refused, or any file is.
///
/// # Errors
/// [`CardWriteError`] naming the refusal.
pub async fn card_create(
    work: &WorkGraph,
    settings: &SettingsDb,
    author: &Author,
    request: CardCreateRequest,
) -> Result<CardWriteOutcome, CardWriteError> {
    card_create_with_locks(work, settings, None, author, request).await
}

/// [`crate::card_write::card_create`], whose recipients are checked
/// by the board-name locks in `sessions` ([`hylla_work::address_message`]): a
/// name whose lock file is there and free is refused, a name with no lock
/// file is sent to with no note, and with no folder every name is stored with
/// a note that it could not be checked.
///
/// # Errors
/// As [`crate::card_write::card_create`].
pub async fn card_create_with_locks(
    work: &WorkGraph,
    settings: &SettingsDb,
    sessions: Option<&std::path::Path>,
    author: &Author,
    request: CardCreateRequest,
) -> Result<CardWriteOutcome, CardWriteError> {
    if request.title.trim().is_empty() {
        return Err(WorkError::EmptyTitle.into());
    }
    let board = hylla_work::board_columns(settings).await?;
    if board.get(&request.column).is_err() {
        return Err(CardWriteError::UndeclaredColumn {
            column: request.column,
        });
    }
    let columns = board.declared()?;
    // A card in a column that is the person's alone reaches no one until it
    // leaves it, so nothing fills in recipients there.
    let private = board.is_private(&request.column);
    let unpicked = request.to.is_none();
    let picked = match request.to {
        Some(to) => to,
        None if private => Vec::new(),
        None => unpicked_recipients(work, settings, author, None, None).await?,
    };
    let Reached { to, not_held } = if private && picked.is_empty() {
        Reached {
            to: Vec::new(),
            not_held: None,
        }
    } else {
        let terms = hylla_work::SendTerms {
            unpicked,
            ..hylla_work::SendTerms::default()
        };
        addressed::<CardWriteError>(work, settings, sessions, author, None, &picked, terms).await?
    };
    let files = attachment_save::probe(work, settings, request.attachments).await?;
    check_mentions(settings, author, &request.body, &request.links).await?;
    let (links, copies) = item_links(work, settings, None, request.links).await?;
    let key = request.key;
    let written = work
        .create_card_with_links(
            NewCard {
                key: key.clone(),
                author: author.clone(),
                title: request.title,
                column: request.column,
                body: request.body,
                to,
            },
            &columns,
            files,
            links,
        )
        .await;
    if written.is_err() {
        remove_copies(&copies);
    }
    // The send under this key is over, whether it landed now or on an
    // earlier try: a file saved for it that it did not link, one the person
    // took out before sending, goes now.
    if matches!(&written, Ok(_) | Err(WorkError::AlreadyExists { .. })) {
        crate::unsent_upload::settle_logged(work, settings, &key).await;
    }
    let (card, attached) = written.map_err(|e| already_saved("card", &key, e))?;
    trust_all(settings, &attached).await?;
    Ok(CardWriteOutcome {
        node_id: card.id.as_str().to_owned(),
        card_id: card.id.as_str().to_owned(),
        attached: attached.len(),
        not_held,
    })
}

/// Writes the comment `request` describes on its card, as `author`, with its
/// files attached to the comment. Nothing is written when the text is blank,
/// the card is not on the board, or any file is refused.
///
/// # Errors
/// [`CardWriteError`] naming the refusal.
pub async fn card_comment(
    work: &WorkGraph,
    settings: &SettingsDb,
    author: &Author,
    request: CardCommentRequest,
) -> Result<CardWriteOutcome, CardWriteError> {
    card_comment_with_locks(work, settings, None, author, request).await
}

/// [`crate::card_write::card_comment`], whose recipients are checked
/// by the board-name locks in `sessions` ([`hylla_work::address_message`]): a
/// name whose lock file is there and free is refused, a name with no lock
/// file is sent to with no note, and with no folder every name is stored with
/// a note that it could not be checked.
///
/// # Errors
/// As [`crate::card_write::card_comment`].
pub async fn card_comment_with_locks(
    work: &WorkGraph,
    settings: &SettingsDb,
    sessions: Option<&std::path::Path>,
    author: &Author,
    request: CardCommentRequest,
) -> Result<CardWriteOutcome, CardWriteError> {
    card_comment_at(
        work,
        settings,
        sessions,
        author,
        request,
        std::time::SystemTime::now(),
    )
    .await
}

/// [`crate::card_write::card_comment_with_locks`] with the sweep of other
/// sends' files judged as of `now`.
pub(crate) async fn card_comment_at(
    work: &WorkGraph,
    settings: &SettingsDb,
    sessions: Option<&std::path::Path>,
    author: &Author,
    request: CardCommentRequest,
    now: std::time::SystemTime,
) -> Result<CardWriteOutcome, CardWriteError> {
    if request.text.trim().is_empty() {
        return Err(CardWriteError::BlankText);
    }
    let not_a_card = || CardWriteError::NotACard {
        card_id: request.card_id.clone(),
    };
    let card_id = crate::parse_node_id(&request.card_id).map_err(|_| not_a_card())?;
    let card = match work.node(&card_id).await {
        Ok(node) if node.kind == WorkNodeKind::Card => node,
        Ok(_) | Err(WorkError::Storage(StorageError::NodeNotFound { .. })) => {
            return Err(not_a_card());
        }
        Err(e) => return Err(e.into()),
    };
    // On a card in a column that is the person's alone, a comment reaches no
    // one until the card leaves it.
    let private = match card.column.as_deref() {
        Some(column) => hylla_work::board_columns(settings)
            .await?
            .is_private(column),
        None => false,
    };
    let unpicked = request.to.is_none();
    let picked = match request.to {
        Some(to) => to,
        None if private => Vec::new(),
        None => unpicked_recipients(work, settings, author, None, Some(&card)).await?,
    };
    let Reached { to, not_held } = if private && picked.is_empty() {
        Reached {
            to: Vec::new(),
            not_held: None,
        }
    } else {
        let terms = hylla_work::SendTerms {
            unpicked,
            ..hylla_work::SendTerms::default()
        };
        addressed::<CardWriteError>(
            work,
            settings,
            sessions,
            author,
            Some(&request.card_id),
            &picked,
            terms,
        )
        .await?
    };
    hylla_work::check_entry_label(settings, request.label.as_deref()).await?;
    // Sent to someone, so it notifies them.
    let meta = EntryMeta {
        label: request.label,
        notify: Some(!to.is_empty()),
    };
    let key = request.key;
    check_mentions(settings, author, &request.text, &request.links).await?;
    // Never this send, wherever the sweep runs: a refused write is tried again
    // from the open sheet with the copy it already uploaded, so that copy must
    // outlive the refusal, and the skip is what keeps it. Before the files are
    // checked, because a file saved for another send can be one this send names:
    // gone, it refuses here with the words still in the box, and never becomes a
    // comment pointing at a file that cannot open.
    crate::unsent_upload::sweep_others_logged(work, settings, now, &key).await;
    let mut files: Vec<NewAttachment> = attachment_save::probe(work, settings, request.attachments)
        .await?
        .into_iter()
        .map(|file| NewAttachment {
            file,
            copy_of: None,
        })
        .collect();
    for markup in request.markups {
        markup_files(work, settings, markup, &mut files).await?;
    }
    let (links, copies) = item_links(work, settings, Some(&card.id), request.links).await?;
    let written = work
        .entry_with_links(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: key.clone(),
                author: author.clone(),
                body: request.text,
                to,
            },
            &card.id,
            files,
            meta,
            links,
        )
        .await;
    if written.is_err() {
        remove_copies(&copies);
    }
    // The send under this key is over, whether it landed now or on an
    // earlier try: a file saved for it that it did not link goes now.
    if matches!(&written, Ok(_) | Err(WorkError::AlreadyExists { .. })) {
        crate::unsent_upload::settle_logged(work, settings, &key).await;
    }
    let (comment, attached) = written.map_err(|e| already_saved("comment", &key, e))?;
    trust_all(settings, &attached).await?;
    Ok(CardWriteOutcome {
        node_id: comment.id.as_str().to_owned(),
        card_id: card.id.as_str().to_owned(),
        attached: attached.len(),
        not_held,
    })
}

/// Adds one marked copy to `files`, after its original when the original is
/// not on the card yet, each checked as an added file is.
async fn markup_files(
    work: &WorkGraph,
    settings: &SettingsDb,
    markup: MarkupCopy,
    files: &mut Vec<NewAttachment>,
) -> Result<(), CardWriteError> {
    let original = match markup.original {
        MarkupOriginal::Attachment { attachment_id } => {
            let id = crate::parse_node_id(&attachment_id)
                .map_err(|_| WorkError::UnknownAttachment { id: attachment_id })?;
            CopyOf::Attached(id)
        }
        MarkupOriginal::File { path } => {
            for file in attachment_save::probe(work, settings, vec![path]).await? {
                files.push(NewAttachment {
                    file,
                    copy_of: None,
                });
            }
            CopyOf::Earlier(files.len() - 1)
        }
    };
    for file in attachment_save::probe(work, settings, vec![markup.path]).await? {
        files.push(NewAttachment {
            file,
            copy_of: Some(original.clone()),
        });
    }
    Ok(())
}

fn already_saved(what: &'static str, key: &str, e: WorkError) -> CardWriteError {
    match e {
        WorkError::AlreadyExists { id } => CardWriteError::AlreadySaved {
            what,
            key: key.to_owned(),
            node_id: id.as_str().to_owned(),
        },
        WorkError::ColumnGoing { column } => CardWriteError::ColumnGoing { column },
        other => other.into(),
    }
}

/// Records every file the person sent as trusted: they chose it.
async fn trust_all(settings: &SettingsDb, attached: &[WorkNode]) -> Result<(), CardWriteError> {
    for node in attached {
        trust_own_file(settings, file_of(node)?).await?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "card_write_links_tests.rs"]
mod links_tests;

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use hylla_storage_sqlite::SqliteStorage;
    use hylla_work::WorkEdgeKind;

    use super::*;
    use crate::dto::KanbanCopyOf;
    use crate::work_board::{attachment_trust, declared_columns, kanban_card};

    async fn work() -> WorkGraph {
        let storage = SqliteStorage::open_in_memory_as(hylla_storage_sqlite::StoreRole::Work)
            .await
            .expect("open");
        WorkGraph::from_storage(std::sync::Arc::new(storage))
            .await
            .expect("schema")
    }

    /// The one default recipient the board in these tests declares.
    const DEFAULT: &str = "planner";

    /// A board with two declared columns, the shipped attachment limit and one
    /// default recipient.
    async fn settings() -> SettingsDb {
        let db = SettingsDb::open_in_memory().await.expect("settings");
        db.seed_default_attachment_limits().await.expect("limits");
        db.board_recipients_set(&hylla_settings::BoardRecipients {
            default: vec![DEFAULT.to_owned()],
        })
        .await
        .expect("recipients");
        db.vocab_column_declare("todo", 1000).await.expect("todo");
        db.vocab_column_declare("done", 1010).await.expect("done");
        db
    }

    fn person() -> Author {
        Author::new("developer").expect("author")
    }

    fn file(dir: &Path, name: &str, bytes: &[u8]) -> String {
        let path: PathBuf = std::fs::canonicalize(dir).expect("real").join(name);
        std::fs::write(&path, bytes).expect("file");
        path.display().to_string()
    }

    async fn a_column(settings: &SettingsDb) -> String {
        declared_columns(settings)
            .await
            .expect("columns")
            .first()
            .expect("a declared column")
            .name
            .clone()
    }

    fn create(key: &str, title: &str, column: &str, files: Vec<String>) -> CardCreateRequest {
        CardCreateRequest {
            key: key.to_owned(),
            title: title.to_owned(),
            body: "Details here".to_owned(),
            column: column.to_owned(),
            to: Some(vec![DEFAULT.to_owned()]),
            attachments: files,
            links: Vec::new(),
        }
    }

    fn to(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| (*s).to_owned()).collect()
    }

    fn comment_to(card_id: &str, key: &str, names: &[&str]) -> CardCommentRequest {
        CardCommentRequest {
            card_id: card_id.to_owned(),
            key: key.to_owned(),
            text: format!("comment {key}"),
            to: Some(to(names)),
            attachments: Vec::new(),
            markups: Vec::new(),
            label: None,
            links: Vec::new(),
        }
    }

    #[tokio::test]
    async fn saved_comment_retry_can_fail_attachment_validation_before_saved_key_check() {
        use hylla_config::{
            Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML,
        };
        let dir = tempfile::tempdir().expect("owned fixture");
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("path");
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("write policy"));
        cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("work limits"));
        let work = WorkGraph::open_at(&path, &cascade)
            .await
            .expect("file work graph");
        let settings = settings().await;
        let column = a_column(&settings).await;
        let card = card_create(
            &work,
            &settings,
            &person(),
            create("retry-validation", "Retry", &column, vec![]),
        )
        .await
        .expect("card");
        let uploads = tempfile::tempdir().expect("owned external attachment folder");
        let attachment = file(uploads.path(), "retry.png", b"\x89PNG\r\n\x1a\ncomment");
        let mut request = comment_to(&card.card_id, "same-attempt", &[DEFAULT]);
        request.attachments = vec![attachment];
        let saved = card_comment(&work, &settings, &person(), request.clone())
            .await
            .expect("first write commits");
        let id = crate::parse_node_id(&saved.node_id).expect("comment id");
        let original = work.node(&id).await.expect("persisted first write");
        let limits = settings
            .attachment_limits()
            .await
            .expect("limits read")
            .expect("declared limits");
        settings
            .attachment_limits_set(&hylla_settings::AttachmentLimits {
                max_bytes: std::num::NonZeroU64::new(1).expect("positive"),
            })
            .await
            .expect("edit limit");
        let refused = card_comment(&work, &settings, &person(), request.clone())
            .await
            .expect_err("retry validation refuses");
        assert!(
            matches!(refused, CardWriteError::Attachment(_)),
            "{refused:?}"
        );
        assert_eq!(
            work.node(&id).await.expect("first write remains").body,
            original.body
        );
        settings
            .attachment_limits_set(&limits)
            .await
            .expect("restore declared limit");
        let duplicate = card_comment(&work, &settings, &person(), request)
            .await
            .expect_err("saved key refuses after validation passes");
        assert!(
            matches!(duplicate, CardWriteError::AlreadySaved { .. }),
            "{duplicate:?}"
        );
    }

    /// A comment send reads its own card's rows and never another card's, so a
    /// send costs the same on a board of any size. Each size sends on a fresh
    /// card, so the sent card's own thread is the same at every size, and both
    /// a picked and an unpicked send are measured.
    #[tokio::test]
    async fn a_comment_send_reads_no_row_of_another_card() {
        use hylla_config::{
            Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML,
        };
        let dir = tempfile::tempdir().expect("owned work database");
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("path");
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("write policy"));
        cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits"));
        let work = WorkGraph::open_at(&path, &cascade)
            .await
            .expect("file work graph");
        let settings = settings().await;
        let column = a_column(&settings).await;
        // (other cards, picked send rows, unpicked send rows, both sends' time)
        let mut measured: Vec<(usize, u64, u64, std::time::Duration)> = Vec::new();
        let mut created = 0;
        for unrelated in [0, 16, 64] {
            for index in created..unrelated {
                let other = card_create(
                    &work,
                    &settings,
                    &person(),
                    create(&format!("other-{index}"), "Other", &column, vec![]),
                )
                .await
                .expect("other card");
                let other_id = crate::parse_node_id(&other.card_id).expect("other id");
                for entry in 0..2 {
                    work.create(
                        NewWorkNode {
                            kind: WorkNodeKind::Comment,
                            key: format!("other-thread-{index}-{entry}"),
                            author: Author::new(format!("writer-{index}")).expect("writer"),
                            body: "Another card's thread. ".repeat(32),
                            to: vec![DEFAULT.to_owned()],
                        },
                        &[(WorkEdgeKind::On, other_id.clone())],
                    )
                    .await
                    .expect("other thread entry");
                }
            }
            created = unrelated;
            let made = card_create(
                &work,
                &settings,
                &person(),
                create(&format!("sent-on-{unrelated}"), "Sent on", &column, vec![]),
            )
            .await
            .expect("card sent on");
            let started = std::time::Instant::now();
            let mut rows = Vec::new();
            for (send, picked) in [("picked", Some(to(&[DEFAULT]))), ("unpicked", None)] {
                let key = format!("send-{unrelated}-{send}");
                let mut request = comment_to(&made.card_id, &key, &[]);
                request.to = picked;
                let before = work
                    .reader_payload_row_count()
                    .expect("real adapter observer");
                let outcome = card_comment(&work, &settings, &person(), request)
                    .await
                    .expect("comment committed");
                rows.push(work.reader_payload_row_count().expect("rows") - before);
                let persisted = work
                    .node(&crate::parse_node_id(&outcome.node_id).expect("id"))
                    .await
                    .expect("independent persisted read");
                assert_eq!(persisted.body, format!("comment {key}"));
                assert_eq!(persisted.to, to(&[DEFAULT]), "{send} send");
            }
            measured.push((unrelated, rows[0], rows[1], started.elapsed()));
        }
        let (_, picked, unpicked, _) = measured[0];
        for &(unrelated, p, u, _) in &measured {
            assert_eq!(
                (p, u),
                (picked, unpicked),
                "beside {unrelated} other cards a send read (picked, unpicked) = ({p}, {u}) \
                 rows; beside none it read ({picked}, {unpicked}): {measured:?}"
            );
        }
    }

    /// A card and a comment go to exactly the names picked, stamped with when
    /// they were sent; a name that has written on the card may be picked as
    /// well as a default one, and the card lists everyone who wrote on it.
    #[tokio::test]
    async fn a_write_goes_to_exactly_the_names_picked() {
        let (work, settings) = (work().await, settings().await);
        let column = a_column(&settings).await;
        let made = card_create(
            &work,
            &settings,
            &person(),
            create("k-to", "Ask around", &column, vec![]),
        )
        .await
        .expect("card");
        let card_id = crate::parse_node_id(&made.card_id).expect("id");
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "from-builder".to_owned(),
                author: Author::new("builder").expect("author"),
                body: "I looked".to_owned(),
                to: to(&["developer"]),
            },
            &[(WorkEdgeKind::On, card_id)],
        )
        .await
        .expect("builder's comment");

        let said = card_comment(
            &work,
            &settings,
            &person(),
            comment_to(&made.card_id, "c-to", &["builder", DEFAULT]),
        )
        .await
        .expect("a writer and a default may both be picked");

        let card = kanban_card(&work, &made.card_id)
            .await
            .expect("read")
            .free_card
            .expect("card");
        assert_eq!(card.to, to(&[DEFAULT]));
        assert!(card.sent_at.is_some(), "the card keeps when it was sent");
        assert_eq!(card.writers, to(&["developer", "builder"]));
        let mine = card
            .comments
            .iter()
            .find(|c| c.id == said.node_id)
            .expect("the comment");
        assert_eq!(mine.to, to(&["builder", DEFAULT]));
        assert!(mine.sent_at.is_some());
        assert!(mine.receipts.is_empty(), "nothing has reached anyone yet");
    }

    /// A session that bound its board name can be sent a new card, though it
    /// is no default and has written nothing yet; a name nobody bound is
    /// refused, with nothing written.
    #[tokio::test]
    async fn a_new_card_may_go_to_any_known_session() {
        let (work, settings) = (work().await, settings().await);
        settings
            .board_identity_bind("valv", "u-valv")
            .await
            .expect("valv bound");
        let column = a_column(&settings).await;
        let mut request = create("k-valv", "For valv", &column, vec![]);
        request.to = Some(to(&["valv"]));
        let made = card_create(&work, &settings, &person(), request)
            .await
            .expect("a known session can be sent a new card");
        let card = kanban_card(&work, &made.card_id)
            .await
            .expect("read")
            .free_card
            .expect("card");
        assert_eq!(card.to, to(&["valv"]));

        let mut request = create("k-ghost", "For nobody", &column, vec![]);
        request.to = Some(to(&["ghost"]));
        let e = card_create(&work, &settings, &person(), request)
            .await
            .expect_err("nobody has that name");
        assert!(matches!(e, CardWriteError::Recipients(_)), "{e:?}");
        assert!(
            kanban_card(&work, "hylla.work@main/card/k-ghost")
                .await
                .expect("read")
                .free_card
                .is_none()
        );
    }

    /// A card or a comment to a name that ran and runs no more (its lock file
    /// there and free) is refused, naming every such name at once, and
    /// nothing is stored; to a running agent, or to a name with no lock file
    /// (a pinned serve takes none), it is stored and tells nothing. The lock
    /// read answers only on macOS.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn names_held_a_write_to_a_name_not_running_is_refused() {
        let (work, settings) = (work().await, settings().await);
        let sessions = tempfile::tempdir().expect("lock folder");
        for name in ["valv", "lagom", "pinned", DEFAULT] {
            settings
                .board_identity_bind(name, &format!("u-{name}"))
                .await
                .expect("bound");
        }
        std::fs::write(sessions.path().join("valv.lock"), b"").expect("a free lock");
        drop(hylla_settings::claim_board_name(sessions.path(), "lagom").expect("lagom ran"));
        let _running = hylla_settings::claim_board_name(sessions.path(), DEFAULT).expect("held");
        let column = a_column(&settings).await;
        let mut request = create("k-gone", "For valv", &column, vec![]);
        request.to = Some(to(&["valv", "lagom", DEFAULT]));
        let refused =
            card_create_with_locks(&work, &settings, Some(sessions.path()), &person(), request)
                .await
                .expect_err("neither valv nor lagom is running");
        assert!(
            matches!(
                &refused,
                CardWriteError::Recipients(RecipientError::NotAlive { names })
                    if *names == to(&["valv", "lagom"])
            ),
            "a free lock file, and one a claim left, are both not running: {refused:?}"
        );
        assert!(
            kanban_card(&work, "hylla.work@main/card/k-gone")
                .await
                .expect("read")
                .free_card
                .is_none(),
            "nothing is stored"
        );
        let mut request = create("k-held", "For the planner", &column, vec![]);
        request.to = Some(to(&[DEFAULT, "pinned"]));
        let made =
            card_create_with_locks(&work, &settings, Some(sessions.path()), &person(), request)
                .await
                .expect("a running agent and a name with no lock file are sent the card");
        let said = card_comment_with_locks(
            &work,
            &settings,
            Some(sessions.path()),
            &person(),
            comment_to(&made.card_id, "c-held", &[DEFAULT]),
        )
        .await
        .expect("comment");
        for outcome in [&made, &said] {
            assert_eq!(outcome.not_held, None, "{outcome:?}");
            assert!(
                serde_json::to_value(outcome)
                    .expect("json")
                    .get("not_held")
                    .is_none()
            );
        }
        let e = card_comment_with_locks(
            &work,
            &settings,
            Some(sessions.path()),
            &person(),
            comment_to(&made.card_id, "c-gone", &["valv", DEFAULT]),
        )
        .await
        .expect_err("valv is not running");
        assert!(
            matches!(
                &e,
                CardWriteError::Recipients(RecipientError::NotAlive { names })
                    if *names == to(&["valv"])
            ),
            "{e:?}"
        );
        assert_eq!(
            recipient_refusal(&RecipientError::NotAlive {
                names: to(&["valv", "lagom"])
            })
            .error,
            "valv and lagom are not running now, so nothing was sent. Send again when they are back, or pick someone else."
        );
    }

    /// A write that picks no one goes to the declared defaults that are not
    /// proven ended; one that ran and runs no more is left out and named to
    /// the sender, and when each one is, the write is refused. The stored
    /// defaults are not changed. The lock read answers only on macOS.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn names_held_unpicked_defaults_not_running_are_skipped() {
        let (work, settings) = (work().await, settings().await);
        settings
            .board_recipients_set(&hylla_settings::BoardRecipients {
                default: to(&[DEFAULT, "valv"]),
            })
            .await
            .expect("recipients");
        let sessions = tempfile::tempdir().expect("lock folder");
        for name in [DEFAULT, "valv"] {
            drop(hylla_settings::claim_board_name(sessions.path(), name).expect("it ran"));
        }
        let column = a_column(&settings).await;
        let unpicked = |key: &str| CardCreateRequest {
            to: None,
            ..create(key, "For whoever runs", &column, vec![])
        };
        let refused = card_create_with_locks(
            &work,
            &settings,
            Some(sessions.path()),
            &person(),
            unpicked("k-none-running"),
        )
        .await
        .expect_err("no default is running");
        assert!(
            matches!(
                &refused,
                CardWriteError::Recipients(RecipientError::NotAlive { names })
                    if *names == to(&[DEFAULT, "valv"])
            ),
            "{refused:?}"
        );
        let _running = hylla_settings::claim_board_name(sessions.path(), DEFAULT).expect("held");
        let made = card_create_with_locks(
            &work,
            &settings,
            Some(sessions.path()),
            &person(),
            unpicked("k-one-running"),
        )
        .await
        .expect("the running default is sent it");
        assert_eq!(
            serde_json::to_value(&made).expect("json")["not_held"],
            serde_json::json!({"names": ["valv"], "note": hylla_work::SKIPPED_NOTE}),
            "{made:?}"
        );
        let card = kanban_card(&work, &made.card_id)
            .await
            .expect("read")
            .free_card
            .expect("card");
        assert_eq!(card.to, to(&[DEFAULT]));
        assert_eq!(
            settings
                .board_recipients()
                .await
                .expect("read")
                .map(|r| r.default),
            Some(to(&[DEFAULT, "valv"])),
            "the declared defaults stay as he set them"
        );
    }

    /// The answer names nothing when nothing is told, and only the core's
    /// text when who runs could not be read.
    #[test]
    fn names_held_a_failed_read_is_told_and_names_nobody() {
        let failed = hylla_work::Addressed {
            to: to(&["valv"]),
            unread: Some(hylla_work::queue_holder::HolderUnknown::UnsupportedPlatform),
            ..hylla_work::Addressed::default()
        };
        assert_eq!(
            told(&failed),
            Some(NotHeld {
                names: Vec::new(),
                note: hylla_work::NOT_READ_NOTE.to_owned(),
            })
        );
        assert_eq!(told(&hylla_work::Addressed::default()), None);
    }

    /// With no lock folder who runs cannot be read, on every system: a card
    /// and a comment refuse nothing, are stored as before, and say so.
    #[tokio::test]
    async fn names_held_no_lock_folder_stores_and_says_it_could_not_check() {
        let (work, settings) = (work().await, settings().await);
        settings
            .board_identity_bind("valv", "u-valv")
            .await
            .expect("valv bound");
        let column = a_column(&settings).await;
        let mut request = create("k-none", "For valv", &column, vec![]);
        request.to = Some(to(&["valv"]));
        let made = card_create_with_locks(&work, &settings, None, &person(), request)
            .await
            .expect("card");
        let said = card_comment_with_locks(
            &work,
            &settings,
            None,
            &person(),
            comment_to(&made.card_id, "c-none", &["valv"]),
        )
        .await
        .expect("comment");
        for outcome in [&made, &said] {
            assert_eq!(
                outcome.not_held,
                Some(NotHeld {
                    names: Vec::new(),
                    note: hylla_work::NOT_READ_NOTE.to_owned(),
                }),
                "{outcome:?}"
            );
            let stored = work
                .node(&crate::parse_node_id(&outcome.node_id).expect("id"))
                .await
                .expect("stored");
            assert_eq!(stored.to, to(&["valv"]), "stored as before");
        }
    }

    /// A change of who a card goes to checks only the names it adds: an added
    /// name not running refuses the change, a change that only takes names
    /// off is never refused for a name that stays, and an added running name
    /// is stored. With no lock folder an added name is stored with the note
    /// that it could not be checked. The lock read answers only on macOS.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn names_held_a_recipients_change_names_only_added_names() {
        let (work, settings) = (work().await, settings().await);
        let sessions = tempfile::tempdir().expect("lock folder");
        for name in ["valv", "lagom", DEFAULT] {
            settings
                .board_identity_bind(name, &format!("u-{name}"))
                .await
                .expect("bound");
        }
        let column = a_column(&settings).await;
        let mut request = create("k-edit", "For valv", &column, vec![]);
        request.to = Some(to(&["valv", DEFAULT]));
        // Made with no lock folder, while valv was still taken to run.
        let card_id = card_create(&work, &settings, &person(), request)
            .await
            .expect("card")
            .card_id;
        let lagom = hylla_settings::claim_board_name(sessions.path(), "lagom").expect("held");
        let id = crate::parse_node_id(&card_id).expect("id");
        let mut cascade = hylla_config::Cascade::new();
        cascade.push(
            hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML)
                .expect("limits definition"),
        );
        let limits = hylla_work::WorkLimits::resolve(&cascade).expect("limits");
        let edit = async |names: Vec<String>| crate::dto::CardEditRequest {
            card_id: card_id.clone(),
            card_version: work.node(&id).await.expect("card").uuid.to_string(),
            title: None,
            body: None,
            links: None,
            to: Some(names),
            editors: None,
            make_project_owned: false,
        };
        let send_to = async |names: Vec<String>| {
            crate::board_control::kanban_card_edit_with_locks(
                &work,
                &settings,
                Some(sessions.path()),
                &limits,
                edit(names).await,
                person(),
            )
            .await
        };
        let added = send_to(to(&["valv", DEFAULT, "lagom"]))
            .await
            .expect("valv stays, lagom runs");
        let removed = send_to(to(&["valv"])).await.expect("only names taken off");
        for outcome in [&added, &removed] {
            assert_eq!(outcome.not_held, None, "{outcome:?}");
        }
        drop(lagom);
        let refused = send_to(to(&["valv", "lagom"]))
            .await
            .expect_err("lagom is added and not running");
        assert!(
            matches!(
                &refused,
                crate::work_board::CardChangeError::Recipients(RecipientError::NotAlive { names })
                    if *names == to(&["lagom"])
            ),
            "{refused:?}"
        );
        let no_folder = crate::board_control::kanban_card_edit(
            &work,
            &settings,
            &limits,
            edit(to(&["valv", DEFAULT])).await,
            person(),
        )
        .await
        .expect("recipients change");
        assert_eq!(
            serde_json::to_value(&no_folder).expect("json")["not_held"],
            serde_json::json!({"names": [], "note": hylla_work::NOT_READ_NOTE}),
            "{no_folder:?}"
        );
        let card = kanban_card(&work, &card_id)
            .await
            .expect("read")
            .free_card
            .expect("card");
        assert_eq!(card.to, to(&["valv", DEFAULT]), "stored as before");
    }

    /// An old name is an alias: a comment addressed to it is stored, and so
    /// delivered, under the one current name it means.
    #[tokio::test]
    async fn an_alias_is_addressed_as_its_current_name() {
        let (work, settings) = (work().await, settings().await);
        settings
            .seed_default_board_aliases()
            .await
            .expect("aliases");
        settings
            .board_identity_bind("orch", "u-orch")
            .await
            .expect("orch bound");
        let column = a_column(&settings).await;
        let made = card_create(
            &work,
            &settings,
            &person(),
            create("k-al", "Old name", &column, vec![]),
        )
        .await
        .expect("card");
        let said = card_comment(
            &work,
            &settings,
            &person(),
            comment_to(&made.card_id, "c-al", &["orchestrator"]),
        )
        .await
        .expect("an alias is a known name");
        let card = kanban_card(&work, &made.card_id)
            .await
            .expect("read")
            .free_card
            .expect("card");
        let mine = card
            .comments
            .iter()
            .find(|c| c.id == said.node_id)
            .expect("the comment");
        assert_eq!(mine.to, to(&["orch"]));
    }

    /// Nothing is read out of the text: an `@` the person typed and did not
    /// pick is plain text. A known name typed after `@` adds no one, an
    /// unknown one refuses nothing, and an email address saves exactly as
    /// typed, in a card and in a comment alike. Only the picked names are
    /// sent to.
    #[tokio::test]
    async fn an_at_sign_in_the_text_never_addresses_or_refuses() {
        let (work, settings) = (work().await, settings().await);
        settings
            .board_identity_bind("valv", "u-valv")
            .await
            .expect("valv bound");
        let column = a_column(&settings).await;
        let typed = "Mail evan@example.com or @valv, cc @ghost and @valvé; see @types/node";
        let mut request = create("k-at", "Ask @valv", &column, vec![]);
        request.body = typed.to_owned();
        request.to = Some(to(&[DEFAULT]));
        let made = card_create(&work, &settings, &person(), request)
            .await
            .expect("an unpicked @ refuses nothing");
        let mut request = comment_to(&made.card_id, "c-at", &[DEFAULT]);
        request.text = typed.to_owned();
        let said = card_comment(&work, &settings, &person(), request)
            .await
            .expect("an unpicked @ refuses nothing");

        let card = kanban_card(&work, &made.card_id)
            .await
            .expect("read")
            .free_card
            .expect("card");
        assert_eq!(card.title, "Ask @valv");
        assert_eq!(card.body, typed, "the text saves untouched");
        assert_eq!(card.to, to(&[DEFAULT]), "only the picked names");
        assert_eq!(card.comments[0].id, said.node_id);
        assert_eq!(card.comments[0].body, typed);
        assert_eq!(card.comments[0].to, to(&[DEFAULT]), "only the picked names");
    }

    /// A client built before `to` existed sends none. Its card and comment go
    /// where the composer sends them untouched: the declared defaults, each
    /// once, never the person writing.
    #[tokio::test]
    async fn a_write_that_names_no_one_goes_to_the_default_recipients() {
        let (work, settings) = (work().await, settings().await);
        settings
            .board_recipients_set(&hylla_settings::BoardRecipients {
                default: to(&[DEFAULT, "developer", "builder"]),
            })
            .await
            .expect("recipients");
        let column = a_column(&settings).await;
        let made = card_create(
            &work,
            &settings,
            &person(),
            serde_json::from_value(serde_json::json!({
                "key": "k-old", "title": "From an old phone", "column": column,
            }))
            .expect("a create with no `to` decodes"),
        )
        .await
        .expect("an old client's card is written");
        let said = card_comment(
            &work,
            &settings,
            &person(),
            serde_json::from_value(serde_json::json!({
                "card_id": made.card_id, "key": "c-old", "text": "still here",
            }))
            .expect("a comment with no `to` decodes"),
        )
        .await
        .expect("an old client's comment is written");

        let card = kanban_card(&work, &made.card_id)
            .await
            .expect("read")
            .free_card
            .expect("card");
        assert_eq!(card.to, to(&[DEFAULT, "builder"]));
        let mine = card
            .comments
            .iter()
            .find(|c| c.id == said.node_id)
            .expect("the comment");
        assert_eq!(mine.to, to(&[DEFAULT, "builder"]));
    }

    /// A default taken off a card hears nothing more from it: a comment on
    /// that card that names no one goes where the composer starts, the
    /// defaults less that one. Another card still goes to it, and so does a
    /// comment there.
    #[tokio::test]
    async fn a_write_that_names_no_one_leaves_out_a_default_taken_off_its_card() {
        let (work, settings) = (work().await, settings().await);
        settings
            .board_recipients_set(&hylla_settings::BoardRecipients {
                default: to(&[DEFAULT, "builder"]),
            })
            .await
            .expect("recipients");
        let column = a_column(&settings).await;
        let unpicked = |key: &str| -> CardCreateRequest {
            serde_json::from_value(serde_json::json!({
                "key": key, "title": "Names no one", "column": column,
            }))
            .expect("a create with no `to` decodes")
        };
        let comment = |card_id: &str, key: &str| -> CardCommentRequest {
            serde_json::from_value(serde_json::json!({
                "card_id": card_id, "key": key, "text": "unpicked",
            }))
            .expect("a comment with no `to` decodes")
        };
        let made = card_create(&work, &settings, &person(), unpicked("k-off"))
            .await
            .expect("card");
        let node = work
            .node(&crate::parse_node_id(&made.card_id).expect("id"))
            .await
            .expect("the card");
        hylla_work::Board::new(&work, &settings)
            .set_recipients(&node, &person(), to(&[DEFAULT]))
            .await
            .expect("builder taken off the card");
        let said = card_comment(&work, &settings, &person(), comment(&made.card_id, "c-off"))
            .await
            .expect("comment");
        let card = kanban_card(&work, &made.card_id)
            .await
            .expect("read")
            .free_card
            .expect("card");
        let mine = card
            .comments
            .iter()
            .find(|c| c.id == said.node_id)
            .expect("the comment");
        assert_eq!(mine.to, to(&[DEFAULT]), "builder hears nothing more here");

        let other = card_create(&work, &settings, &person(), unpicked("k-other"))
            .await
            .expect("another card");
        let there = card_comment(
            &work,
            &settings,
            &person(),
            comment(&other.card_id, "c-other"),
        )
        .await
        .expect("comment");
        let card = kanban_card(&work, &other.card_id)
            .await
            .expect("read")
            .free_card
            .expect("card");
        assert_eq!(card.to, to(&[DEFAULT, "builder"]));
        let theirs = card
            .comments
            .iter()
            .find(|c| c.id == there.node_id)
            .expect("the comment");
        assert_eq!(
            theirs.to,
            to(&[DEFAULT, "builder"]),
            "every other card still"
        );
    }

    /// Two cards drafted in a column that is the person's alone: one with
    /// builder unticked, one that never held builder, the control. With `sent`
    /// each leaves by a move; without it the column turns public and no card
    /// moves, so no sending line exists to read a removal from.
    async fn drafted_with_builder_unticked(
        work: &WorkGraph,
        settings: &SettingsDb,
        sent: bool,
    ) -> (String, String) {
        settings
            .board_recipients_set(&hylla_settings::BoardRecipients {
                default: to(&[DEFAULT, "builder"]),
            })
            .await
            .expect("recipients");
        settings
            .board_column_add("ideas", Some("Ideas"))
            .await
            .expect("add");
        settings
            .board_column_set_private("ideas", true)
            .await
            .expect("private");
        let board = hylla_work::Board::new(work, settings);
        let mut cards = Vec::new();
        for (key, names, untick) in [
            ("k-off", vec!["builder", DEFAULT], true),
            ("k-control", vec![DEFAULT], false),
        ] {
            let made = card_create(
                work,
                settings,
                &person(),
                serde_json::from_value(serde_json::json!({
                    "key": key, "title": format!("Card {key}"), "column": "ideas", "to": names,
                }))
                .expect("decodes"),
            )
            .await
            .expect("a private card");
            let mut node = work
                .node(&crate::parse_node_id(&made.card_id).expect("id"))
                .await
                .expect("the card");
            if untick {
                node = board
                    .set_recipients(&node, &person(), to(&[DEFAULT]))
                    .await
                    .expect("builder unticked");
            }
            if sent {
                board
                    .place(&node, &person(), "todo", None)
                    .await
                    .expect("sent");
            }
            cards.push(made.card_id);
        }
        if !sent {
            settings
                .board_column_set_private("ideas", false)
                .await
                .expect("public");
        }
        let control = cards.pop().expect("the control");
        let off = cards.pop().expect("the card that took builder off");
        (off, control)
    }

    /// Whom a comment naming no one on `card_id` goes to.
    async fn unpicked_comment(
        work: &WorkGraph,
        settings: &SettingsDb,
        card_id: &str,
        key: &str,
    ) -> Vec<String> {
        let said = card_comment(
            work,
            settings,
            &person(),
            serde_json::from_value(serde_json::json!({
                "card_id": card_id, "key": key, "text": "unpicked",
            }))
            .expect("a comment with no `to` decodes"),
        )
        .await
        .expect("comment");
        let card = kanban_card(work, card_id)
            .await
            .expect("read")
            .free_card
            .expect("card");
        card.comments
            .iter()
            .find(|c| c.id == said.node_id)
            .expect("the comment")
            .to
            .clone()
    }

    /// A line's fixed words name no one, and the person's route keeps the
    /// names that later writes read back.
    async fn assert_person_reads_the_names(work: &WorkGraph, card_id: &str) {
        let card = kanban_card(work, card_id)
            .await
            .expect("read")
            .free_card
            .expect("card");
        let line = card
            .history
            .iter()
            .find(|c| {
                c.change
                    .as_ref()
                    .is_some_and(|change| change["action"] == "recipients")
            })
            .expect("the recipients line");
        assert_eq!(line.body, "Changed who it goes to.");
        assert_eq!(
            line.change,
            Some(serde_json::json!({"action": "recipients", "removed": ["builder"]})),
            "the person's route keeps the names"
        );
    }

    /// A default unticked in a column that is the person's alone stays off the
    /// card once it is sent, though the line's words name no one. The control
    /// sends the same way with no default ever taken off.
    #[tokio::test]
    async fn an_unpicked_comment_leaves_out_a_default_unticked_in_a_private_column() {
        let (work, settings) = (work().await, settings().await);
        let (off, control) = drafted_with_builder_unticked(&work, &settings, true).await;
        assert_eq!(
            unpicked_comment(&work, &settings, &off, "c-off").await,
            to(&[DEFAULT]),
            "builder hears nothing more here"
        );
        assert_person_reads_the_names(&work, &off).await;
        assert_eq!(
            unpicked_comment(&work, &settings, &control, "c-control").await,
            to(&[DEFAULT, "builder"]),
            "no default was taken off this card"
        );
    }

    /// The same when the column turns public and the card never moves: the
    /// line is all that records the removal, and its words do not.
    #[tokio::test]
    async fn an_unpicked_comment_leaves_out_a_default_unticked_in_a_column_turned_public() {
        let (work, settings) = (work().await, settings().await);
        let (off, control) = drafted_with_builder_unticked(&work, &settings, false).await;
        let card = kanban_card(&work, &off)
            .await
            .expect("read")
            .free_card
            .expect("card");
        assert_eq!(card.column, "ideas", "the card never moved");
        assert_eq!(
            unpicked_comment(&work, &settings, &off, "c-off").await,
            to(&[DEFAULT]),
            "builder hears nothing more here"
        );
        assert_person_reads_the_names(&work, &off).await;
        assert_eq!(
            unpicked_comment(&work, &settings, &control, "c-control").await,
            to(&[DEFAULT, "builder"]),
            "no default was taken off this card"
        );
    }

    /// A card the person makes in a column that is theirs alone, and a
    /// comment on it, name no one when the client names no one: nothing in
    /// it reaches anyone until it leaves. The same writes in an open column
    /// go to the defaults.
    #[tokio::test]
    async fn a_write_in_a_private_column_goes_to_no_one_unasked() {
        let (work, settings) = (work().await, settings().await);
        settings
            .board_column_add("ideas", Some("Ideas"))
            .await
            .expect("add");
        settings
            .board_column_set_private("ideas", true)
            .await
            .expect("private");
        let unnamed = |key: &str, column: &str| -> CardCreateRequest {
            serde_json::from_value(serde_json::json!({
                "key": key, "title": format!("Card {key}"), "column": column,
            }))
            .expect("decodes")
        };
        let private = card_create(&work, &settings, &person(), unnamed("k-p", "ideas"))
            .await
            .expect("a private card");
        let said = card_comment(
            &work,
            &settings,
            &person(),
            serde_json::from_value(serde_json::json!({
                "card_id": private.card_id, "key": "c-p", "text": "half a thought",
            }))
            .expect("decodes"),
        )
        .await
        .expect("a comment on it");
        let card = kanban_card(&work, &private.card_id)
            .await
            .expect("read")
            .free_card
            .expect("card");
        assert!(card.to.is_empty(), "the card names no one: {:?}", card.to);
        let mine = card
            .comments
            .iter()
            .find(|c| c.id == said.node_id)
            .expect("the comment");
        assert!(
            mine.to.is_empty(),
            "the comment names no one: {:?}",
            mine.to
        );

        let open = card_create(&work, &settings, &person(), unnamed("k-o", "todo"))
            .await
            .expect("an open card");
        let card = kanban_card(&work, &open.card_id)
            .await
            .expect("read")
            .free_card
            .expect("card");
        assert_eq!(card.to, to(&[DEFAULT]), "an open column still sends");
    }

    /// Limit: a pick is the person's own choice, so a comment written in a
    /// private column keeps it, and whoever it names reads it once the card is
    /// sent, though the card itself does not go to them.
    #[tokio::test]
    async fn a_comment_with_a_pick_in_a_private_column_keeps_it_after_sending_limit() {
        let (work, settings) = (work().await, settings().await);
        settings
            .board_recipients_set(&hylla_settings::BoardRecipients {
                default: to(&[DEFAULT, "builder"]),
            })
            .await
            .expect("recipients");
        settings
            .board_column_add("ideas", Some("Ideas"))
            .await
            .expect("add");
        settings
            .board_column_set_private("ideas", true)
            .await
            .expect("private");
        let made = card_create(
            &work,
            &settings,
            &person(),
            create("k-picked", "Picked", "ideas", Vec::new()),
        )
        .await
        .expect("a private card");
        let said = card_comment(
            &work,
            &settings,
            &person(),
            comment_to(&made.card_id, "c-picked", &["builder"]),
        )
        .await
        .expect("a comment with a pick");
        let comment = crate::parse_node_id(&said.node_id).expect("id");
        let card_id = crate::parse_node_id(&made.card_id).expect("id");
        let node = work.node(&card_id).await.expect("the card");
        assert_eq!(node.to, to(&[DEFAULT]), "the pick is the comment's alone");
        assert_eq!(
            work.node(&comment).await.expect("the comment").to,
            to(&["builder"]),
            "stored as picked while private"
        );
        hylla_work::Board::new(&work, &settings)
            .place(&node, &person(), "todo", None)
            .await
            .expect("sent");
        assert_eq!(
            work.node(&card_id)
                .await
                .expect("the card")
                .column
                .as_deref(),
            Some("todo"),
            "the card left the private column"
        );
        assert_eq!(
            work.node(&comment).await.expect("the comment").to,
            to(&["builder"]),
            "sending leaves the pick as stored"
        );
    }

    /// With no default recipient left once the person is set aside, a write
    /// that names no one would reach no one, so it is refused as an empty
    /// pick is.
    #[tokio::test]
    async fn a_write_that_names_no_one_on_a_board_with_no_defaults_is_refused() {
        let (work, settings) = (work().await, settings().await);
        settings
            .board_recipients_set(&hylla_settings::BoardRecipients {
                default: to(&["developer"]),
            })
            .await
            .expect("recipients");
        let column = a_column(&settings).await;
        let e = card_create(
            &work,
            &settings,
            &person(),
            serde_json::from_value(serde_json::json!({
                "key": "k-none", "title": "Nobody", "column": column,
            }))
            .expect("decodes"),
        )
        .await
        .expect_err("reaches no one");
        assert!(
            matches!(e, CardWriteError::Recipients(RecipientError::NoneChosen)),
            "{e:?}"
        );
    }

    /// An empty list, a repeated name, the person themself and a name nobody
    /// can pick are each refused before anything is written, card or comment.
    #[tokio::test]
    async fn refused_recipients_write_nothing() {
        let (work, settings) = (work().await, settings().await);
        let column = a_column(&settings).await;
        for (names, refused) in [
            (to(&[]), RecipientError::NoneChosen),
            (
                to(&[DEFAULT, DEFAULT]),
                RecipientError::Repeated {
                    name: DEFAULT.to_owned(),
                },
            ),
            (
                to(&["developer"]),
                RecipientError::ToSelf {
                    name: "developer".to_owned(),
                },
            ),
            (
                to(&["stranger"]),
                RecipientError::Unknown {
                    names: vec!["stranger".to_owned()],
                },
            ),
        ] {
            let mut request = create("k-bad", "Nobody", &column, vec![]);
            request.to = Some(names.clone());
            let e = card_create(&work, &settings, &person(), request)
                .await
                .expect_err("refused");
            assert!(
                matches!(&e, CardWriteError::Recipients(r) if *r == refused),
                "{names:?}: {e:?}"
            );
            assert!(
                kanban_card(&work, "hylla.work@main/card/k-bad")
                    .await
                    .expect("read")
                    .free_card
                    .is_none(),
                "{names:?}: a card was written"
            );
        }

        let card = card_create(
            &work,
            &settings,
            &person(),
            create("k-ok", "Fine", &column, vec![]),
        )
        .await
        .expect("card");
        for names in [&[][..], &["stranger"], &["developer"], &[DEFAULT, DEFAULT]] {
            let e = card_comment(
                &work,
                &settings,
                &person(),
                comment_to(&card.card_id, "c-bad", names),
            )
            .await
            .expect_err("refused");
            assert!(
                matches!(e, CardWriteError::Recipients(_)),
                "{names:?}: {e:?}"
            );
        }
        let read = kanban_card(&work, &card.card_id)
            .await
            .expect("read")
            .free_card
            .expect("card");
        assert!(read.comments.is_empty(), "a refused comment was written");
    }

    /// A new card lands in its column with its files on the card itself, each
    /// with the time it was added and the folder it is in, and each trusted.
    #[tokio::test]
    async fn a_new_card_carries_the_files_it_was_made_with() {
        let (work, settings) = (work().await, settings().await);
        let dir = tempfile::tempdir().expect("dir");
        let shot = file(dir.path(), "shot.png", b"\x89PNG\r\n\x1a\nnew-card");
        let column = a_column(&settings).await;

        let made = card_create(
            &work,
            &settings,
            &person(),
            create("k-1", "Fix the login", &column, vec![shot.clone()]),
        )
        .await
        .expect("created");
        assert_eq!(made.attached, 1);

        let read = kanban_card(&work, &made.card_id).await.expect("read");
        let card = read.free_card.expect("a board card");
        assert_eq!(
            (
                card.title.as_str(),
                card.body.as_str(),
                card.column.as_str()
            ),
            ("Fix the login", "Details here", column.as_str())
        );
        assert_eq!(card.attachments.len(), 1);
        let a = &card.attachments[0];
        assert_eq!(a.file_name, "shot.png");
        assert_eq!(a.author, "developer");
        assert!(a.added_at.is_some(), "the time it was added is recorded");
        assert_eq!(
            a.folder,
            Path::new(&shot)
                .parent()
                .expect("folder")
                .display()
                .to_string()
        );
        let trust = attachment_trust(&work, &settings, &a.attachment_id)
            .await
            .expect("trust");
        assert_eq!(trust.state, "trusted", "a file the person added is trusted");
    }

    /// A comment's files hang on the comment, not on the card, so the card
    /// shows them with the words they came with.
    #[tokio::test]
    async fn a_comments_files_are_tied_to_the_comment() {
        let (work, settings) = (work().await, settings().await);
        let dir = tempfile::tempdir().expect("dir");
        let notes = file(dir.path(), "notes.txt", b"what I saw");
        let column = a_column(&settings).await;
        let card = card_create(
            &work,
            &settings,
            &person(),
            create("k-2", "Bug", &column, vec![]),
        )
        .await
        .expect("card");

        let said = card_comment(
            &work,
            &settings,
            &person(),
            CardCommentRequest {
                card_id: card.card_id.clone(),
                key: "c-1".to_owned(),
                text: "Here is what I saw".to_owned(),
                to: Some(to(&[DEFAULT])),
                attachments: vec![notes.clone()],
                markups: Vec::new(),
                label: None,
                links: Vec::new(),
            },
        )
        .await
        .expect("commented");
        assert_eq!(
            (said.card_id.as_str(), said.attached),
            (card.card_id.as_str(), 1)
        );

        let read = kanban_card(&work, &card.card_id)
            .await
            .expect("read")
            .free_card
            .expect("board card");
        assert!(
            read.attachments.is_empty(),
            "nothing hangs on the card itself"
        );
        assert_eq!(read.comments.len(), 1);
        let comment = &read.comments[0];
        assert_eq!(comment.id, said.node_id);
        assert_eq!(comment.body, "Here is what I saw");
        assert_eq!(comment.author, "developer");
        assert_eq!(comment.attachments.len(), 1);
        let a = &comment.attachments[0];
        assert_eq!(a.file_name, "notes.txt");
        assert_eq!(
            a.folder,
            Path::new(&notes)
                .parent()
                .expect("folder")
                .display()
                .to_string()
        );
        assert!(a.added_at.is_some());
    }

    /// Every refusal comes before any write: a refused file, a blank title, an
    /// undeclared column, a blank comment and a card that is not there leave
    /// the board as it was. A key sent again is already saved, not a second
    /// card.
    #[tokio::test]
    async fn a_refused_write_leaves_nothing_behind() {
        let (work, settings) = (work().await, settings().await);
        let dir = tempfile::tempdir().expect("dir");
        let column = a_column(&settings).await;
        let missing = dir.path().join("gone.png").display().to_string();
        let shot = file(dir.path(), "shot.png", b"\x89PNG\r\n\x1a\nkept");

        let refused = card_create(
            &work,
            &settings,
            &person(),
            create(
                "k-3",
                "With a missing file",
                &column,
                vec![shot.clone(), missing],
            ),
        )
        .await
        .expect_err("a missing file");
        assert!(
            matches!(refused, CardWriteError::Attachment(_)),
            "{refused:?}"
        );
        assert!(
            kanban_card(&work, "hylla.work@main/card/k-3")
                .await
                .expect("read")
                .free_card
                .is_none(),
            "no card was written"
        );

        for (title, col) in [("  ", column.as_str()), ("Two\nlines", column.as_str())] {
            let e = card_create(
                &work,
                &settings,
                &person(),
                create("k-4", title, col, vec![]),
            )
            .await
            .expect_err("a refused title");
            assert!(matches!(e, CardWriteError::Work(_)), "{e:?}");
        }
        let e = card_create(
            &work,
            &settings,
            &person(),
            create("k-4", "Fine", "nowhere", vec![]),
        )
        .await
        .expect_err("an undeclared column");
        assert!(
            matches!(e, CardWriteError::UndeclaredColumn { .. }),
            "{e:?}"
        );
        assert!(
            kanban_card(&work, "hylla.work@main/card/k-4")
                .await
                .expect("read")
                .free_card
                .is_none()
        );

        let card = card_create(
            &work,
            &settings,
            &person(),
            create("k-5", "Once", &column, vec![]),
        )
        .await
        .expect("card");
        let again = card_create(
            &work,
            &settings,
            &person(),
            create("k-5", "Once", &column, vec![]),
        )
        .await
        .expect_err("the same key again");
        assert!(
            matches!(again, CardWriteError::AlreadySaved { what: "card", .. }),
            "{again:?}"
        );

        let comment = |card_id: &str, text: &str, files: Vec<String>| CardCommentRequest {
            card_id: card_id.to_owned(),
            key: "c-2".to_owned(),
            text: text.to_owned(),
            to: Some(to(&[DEFAULT])),
            attachments: files,
            markups: Vec::new(),
            label: None,
            links: Vec::new(),
        };
        let e = card_comment(
            &work,
            &settings,
            &person(),
            comment(&card.card_id, " \n", vec![]),
        )
        .await
        .expect_err("blank");
        assert!(matches!(e, CardWriteError::BlankText), "{e:?}");
        let e = card_comment(
            &work,
            &settings,
            &person(),
            comment("hylla.work@main/card/never", "hello", vec![]),
        )
        .await
        .expect_err("no such card");
        assert!(matches!(e, CardWriteError::NotACard { .. }), "{e:?}");
        let e = card_comment(
            &work,
            &settings,
            &person(),
            comment(
                &card.card_id,
                "hello",
                vec![dir.path().join("nope").display().to_string()],
            ),
        )
        .await
        .expect_err("a missing file");
        assert!(matches!(e, CardWriteError::Attachment(_)), "{e:?}");
        let read = kanban_card(&work, &card.card_id)
            .await
            .expect("read")
            .free_card
            .expect("card");
        assert!(read.comments.is_empty(), "no comment was written");
        assert!(read.attachments.is_empty());
        assert_eq!(
            std::fs::read(&shot).expect("untouched"),
            b"\x89PNG\r\n\x1a\nkept"
        );
    }

    fn markup(path: &str, original: MarkupOriginal) -> MarkupCopy {
        MarkupCopy {
            path: path.to_owned(),
            original,
        }
    }

    /// A marked copy of a file on the card lands on the comment, says what it
    /// is a copy of when the card is read, and is trusted as the person's own.
    #[tokio::test]
    async fn a_marked_copy_reads_back_as_a_copy_of_its_original() {
        let (work, settings) = (work().await, settings().await);
        let dir = tempfile::tempdir().expect("dir");
        let shot = file(dir.path(), "shot.png", b"\x89PNG\r\n\x1a\noriginal");
        let inked = file(dir.path(), "shot-markup.png", b"\x89PNG\r\n\x1a\ninked");
        let column = a_column(&settings).await;
        let card = card_create(
            &work,
            &settings,
            &person(),
            create("m-1", "Title cut off", &column, vec![shot]),
        )
        .await
        .expect("card");
        let original = kanban_card(&work, &card.card_id)
            .await
            .expect("read")
            .free_card
            .expect("card")
            .attachments[0]
            .clone();

        let mut request = comment_to(&card.card_id, "m-c1", &[DEFAULT]);
        request.text = "Cut off here".to_owned();
        request.markups = vec![markup(
            &inked,
            MarkupOriginal::Attachment {
                attachment_id: original.attachment_id.clone(),
            },
        )];
        let said = card_comment(&work, &settings, &person(), request)
            .await
            .expect("sent");
        assert_eq!(said.attached, 1);

        let read = kanban_card(&work, &card.card_id)
            .await
            .expect("read")
            .free_card
            .expect("card");
        assert_eq!(read.attachments.len(), 1, "the original stays on the card");
        assert_eq!(read.attachments[0].copy_of, None);
        let copy = &read.comments[0].attachments[0];
        assert_eq!(copy.file_name, "shot-markup.png");
        assert_eq!(copy.author, "developer");
        assert_eq!(
            copy.copy_of,
            Some(KanbanCopyOf {
                attachment_id: original.attachment_id.clone(),
                file_name: "shot.png".to_owned(),
            })
        );
        let meta = crate::work_board::attachment_meta(&work, &copy.attachment_id)
            .await
            .expect("meta");
        assert_eq!(meta.copy_of, copy.copy_of, "a read by id says it too");
        let trust = attachment_trust(&work, &settings, &copy.attachment_id)
            .await
            .expect("trust");
        assert_eq!(trust.state, "trusted");
    }

    /// A file not on the card yet goes on the comment beside its copy.
    #[tokio::test]
    async fn an_original_not_on_the_card_goes_on_the_comment_beside_its_copy() {
        let (work, settings) = (work().await, settings().await);
        let dir = tempfile::tempdir().expect("dir");
        let page = file(dir.path(), "page.pdf", b"%PDF-1.7 original");
        let inked = file(dir.path(), "page-markup.pdf", b"%PDF-1.7 inked");
        let column = a_column(&settings).await;
        let card = card_create(
            &work,
            &settings,
            &person(),
            create("m-2", "Page", &column, vec![]),
        )
        .await
        .expect("card");
        let mut request = comment_to(&card.card_id, "m-c2", &[DEFAULT]);
        request.markups = vec![markup(&inked, MarkupOriginal::File { path: page })];
        card_comment(&work, &settings, &person(), request)
            .await
            .expect("sent");
        let read = kanban_card(&work, &card.card_id)
            .await
            .expect("read")
            .free_card
            .expect("card");
        let files = &read.comments[0].attachments;
        assert_eq!(
            files
                .iter()
                .map(|a| a.file_name.as_str())
                .collect::<Vec<_>>(),
            ["page.pdf", "page-markup.pdf"]
        );
        assert_eq!(
            files[1].copy_of.as_ref().map(|o| o.attachment_id.as_str()),
            Some(files[0].attachment_id.as_str())
        );
    }

    /// A copy of a file on another card, of something that is no file, or a
    /// missing copy, is refused before the comment is written.
    #[tokio::test]
    async fn a_marked_copy_with_a_refused_original_writes_nothing() {
        let (work, settings) = (work().await, settings().await);
        let dir = tempfile::tempdir().expect("dir");
        let other_shot = file(dir.path(), "other.png", b"\x89PNG\r\n\x1a\nother");
        let inked = file(dir.path(), "x-markup.png", b"\x89PNG\r\n\x1a\nx");
        let column = a_column(&settings).await;
        let here = card_create(
            &work,
            &settings,
            &person(),
            create("m-3", "Here", &column, vec![]),
        )
        .await
        .expect("card");
        let there = card_create(
            &work,
            &settings,
            &person(),
            create("m-4", "There", &column, vec![other_shot]),
        )
        .await
        .expect("card");
        let theirs = kanban_card(&work, &there.card_id)
            .await
            .expect("read")
            .free_card
            .expect("card")
            .attachments[0]
            .attachment_id
            .clone();
        for (what, original, path) in [
            (
                "another card's file",
                MarkupOriginal::Attachment {
                    attachment_id: theirs.clone(),
                },
                inked.clone(),
            ),
            (
                "not an id",
                MarkupOriginal::Attachment {
                    attachment_id: "nothing".to_owned(),
                },
                inked.clone(),
            ),
            (
                "the card itself",
                MarkupOriginal::Attachment {
                    attachment_id: here.card_id.clone(),
                },
                inked.clone(),
            ),
            (
                "a copy that is not there",
                MarkupOriginal::Attachment {
                    attachment_id: theirs.clone(),
                },
                dir.path().join("gone.png").display().to_string(),
            ),
        ] {
            let mut request = comment_to(&here.card_id, "m-c3", &[DEFAULT]);
            request.markups = vec![markup(&path, original)];
            let e = card_comment(&work, &settings, &person(), request)
                .await
                .expect_err(what);
            assert!(
                card_write_refusal(&e).error.ends_with('.'),
                "{what}: said in words"
            );
        }
        let read = kanban_card(&work, &here.card_id)
            .await
            .expect("read")
            .free_card
            .expect("card");
        assert!(read.comments.is_empty(), "no comment was written");
        assert_eq!(
            work.nodes_of(WorkNodeKind::Attachment)
                .await
                .expect("files")
                .len(),
            1,
            "only the other card's file exists"
        );
    }

    /// The comment and its files are one write: a send that got no reply and
    /// is sent again is refused whole, never a second comment or file.
    #[tokio::test]
    async fn a_comment_and_its_files_are_one_write() {
        let (work, settings) = (work().await, settings().await);
        let dir = tempfile::tempdir().expect("dir");
        let a = file(dir.path(), "a.png", b"\x89PNG\r\n\x1a\na");
        let b = file(dir.path(), "b.png", b"\x89PNG\r\n\x1a\nb");
        let column = a_column(&settings).await;
        let card = card_create(
            &work,
            &settings,
            &person(),
            create("m-5", "Two", &column, vec![]),
        )
        .await
        .expect("card");
        let mut request = comment_to(&card.card_id, "m-c5", &[DEFAULT]);
        request.attachments = vec![a, b];
        let before = work.high_water().await.expect("mark");
        card_comment(&work, &settings, &person(), request.clone())
            .await
            .expect("sent");
        let after = work.high_water().await.expect("mark");
        let scale = hylla_model::Snapshot::SCALE;
        assert_eq!(after.value() / scale - before.value() / scale, 1);
        let again = card_comment(&work, &settings, &person(), request)
            .await
            .expect_err("sent again");
        assert!(
            matches!(
                again,
                CardWriteError::AlreadySaved {
                    what: "comment",
                    ..
                }
            ),
            "{again:?}"
        );
        assert_eq!(
            work.nodes_of(WorkNodeKind::Attachment)
                .await
                .expect("files")
                .len(),
            2
        );
    }

    /// Each refusal reads as one short sentence the person can act on.
    #[test]
    fn refusals_are_said_in_plain_words() {
        let cases = [
            (CardWriteError::BlankText, "Write something first."),
            (
                CardWriteError::Work(WorkError::EmptyTitle),
                "Give the card a title.",
            ),
            (
                CardWriteError::UndeclaredColumn {
                    column: "x".to_owned(),
                },
                "That column is not on this board. Pick another.",
            ),
            (
                CardWriteError::AlreadySaved {
                    what: "card",
                    key: "k".to_owned(),
                    node_id: "hylla.work@main/card/k".to_owned(),
                },
                "This was already saved. Check the board before sending it again.",
            ),
            (
                CardWriteError::Recipients(RecipientError::NoneChosen),
                "Pick who gets this.",
            ),
            (
                CardWriteError::Recipients(RecipientError::Unknown {
                    names: vec!["stranger".to_owned()],
                }),
                "No one here is called stranger. Pick from the list.",
            ),
            (
                CardWriteError::Recipients(RecipientError::Unknown {
                    names: vec!["ghost".to_owned(), "media".to_owned(), "valvé".to_owned()],
                }),
                "No one here is called ghost, media or valvé. Pick from the list.",
            ),
            (
                CardWriteError::Recipients(RecipientError::ToSelf {
                    name: "developer".to_owned(),
                }),
                "You cannot send this to yourself. Remove developer.",
            ),
            (
                CardWriteError::Recipients(RecipientError::Repeated {
                    name: "planner".to_owned(),
                }),
                "planner is picked twice. Remove one.",
            ),
        ];
        for (e, said) in cases {
            assert_eq!(card_write_refusal(&e).error, said);
        }
    }
}
