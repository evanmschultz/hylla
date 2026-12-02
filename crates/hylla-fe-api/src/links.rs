//! What the `[[` picker offers, one mode at a time, page by page with
//! its total said, and what each linked file on a card reads as today.
//!
//! The picker's answer is drained by cursor: every page says where it starts,
//! how many candidates match in all, and where the next page starts, so a
//! page that holds fewer than match is never mistaken for all of them.
//! Comments searched across the board say no total: the search stops when
//! the page is full ([`crate::links_comments`]), and `next` alone says more
//! follow.

use hylla_settings::{FileTrust, SettingsDb, SettingsError};
use hylla_work::{Changed, Place, Sight, SightHead, Subject, WorkError, WorkGraph};
use serde::{Deserialize, Serialize};

use crate::dto::{KanbanEntry, KanbanFreeCard};
use crate::work_board::{KanbanBoardError, file_of, kanban_card_unplaced};

/// Why the picker or a card's link status could not be read.
#[derive(Debug, thiserror::Error)]
pub enum LinksError {
    /// The id names no card on the board.
    #[error("{card_id:?} is not a card on the board")]
    NotACard {
        /// The id as given.
        card_id: String,
    },
    /// A page that may hold nothing answers nothing.
    #[error("a page must hold at least one candidate")]
    EmptyPage,
    /// Card mode was asked for one column's cards, and the board declares no
    /// column of that name.
    #[error("{column:?} is not a column on this board")]
    NotAColumn {
        /// The name as given.
        column: String,
    },
    /// Comment mode lists the entries of one card, and none was named, nor
    /// two letters typed to search every card's.
    #[error("comment mode needs in_card: the card whose comments to offer")]
    NoCardChosen,
    /// A cursor past the last candidate, which no earlier page gave.
    #[error("{cursor} is past the last of the {total} candidates")]
    BadCursor {
        /// The cursor as given.
        cursor: u64,
        /// How many candidates match.
        total: u64,
    },
    /// Not even one candidate fits the declared phone-link frame, so no page
    /// can be answered whole.
    #[error(
        "a candidate needs {needs} bytes but one phone-link frame carries {room}; raise tuning.max_frame_bytes"
    )]
    PageTooSmall {
        /// What the page would serialize to with its first candidate.
        needs: usize,
        /// What one answer frame carries.
        room: usize,
    },
    /// A page could not be encoded to be measured against the frame.
    #[error("a page could not be encoded: {reason}")]
    Encode {
        /// Why.
        reason: String,
    },
    /// The open project's files could not be listed.
    #[error("the files of {project} could not be listed: {reason}")]
    Files {
        /// The open project.
        project: String,
        /// Why.
        reason: String,
    },
    /// The board could not be read.
    #[error(transparent)]
    Board(#[from] KanbanBoardError),
    /// Work-graph failure.
    #[error(transparent)]
    Work(#[from] WorkError),
    /// Settings failure.
    #[error(transparent)]
    Settings(#[from] SettingsError),
}

/// Which one kind of thing the picker shows: its modes are
/// never mixed in one list. People are picked with "@", never here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkMode {
    /// Files in the open project.
    File,
    /// Cards on the board.
    Card,
    /// Comments, questions, answers and outcomes on one card, `in_card`, or
    /// without it, those on any card whose text holds the typed words.
    Comment,
}

/// The picker asks for one page of what it may offer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkCandidatesRequest {
    /// The one kind of thing this page offers.
    pub mode: LinkMode,
    /// In comment mode, the card whose entries are offered, as a file's
    /// lines are chosen inside the file; ignored otherwise.
    /// Absent, comment mode searches the entries of every card for a query
    /// of two or more letters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_card: Option<String>,
    /// The card being written on; absent while a new card is written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card_id: Option<String>,
    /// The column a new card is being made in, which decides whether cards
    /// in private columns are offered; ignored when `card_id` names a card.
    /// It says where the text is written, never which cards are listed: that
    /// is `in_column`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<String>,
    /// In card mode, list only the cards in the column of this name; absent
    /// lists every column. A name the board does not declare is refused. A
    /// private column is listed only as far as the writer may see it, so
    /// while public text is written it lists nothing. Comments searched
    /// across the board are filtered the same way, by their card's column.
    /// Ignored in file mode and for one card's comments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_column: Option<String>,
    /// In card mode, offer archived cards too, after the board's cards of an
    /// equal match; false offers only cards on the board. Comments searched
    /// across the board come from archived cards too only when set. Ignored
    /// in file mode and for one card's comments.
    #[serde(default)]
    pub archived: bool,
    /// What the person typed after `[[`; matched case-blind anywhere in a
    /// candidate's name, and a card also by the words of its title. Empty
    /// offers everything.
    #[serde(default)]
    pub query: String,
    /// Where this page starts: the previous page's `next`; absent for the
    /// first page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<u64>,
    /// The most this page may hold. A page also holds no more than one
    /// answer frame of the declared phone link carries; either way its
    /// `next` says where the rest starts.
    pub limit: u32,
}

/// One thing the picker may link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LinkCandidate {
    /// A file in the open project.
    File {
        /// Its absolute path, as a link request names it.
        path: String,
        /// Its path inside the project, as the picker shows it.
        relative: String,
    },
    /// A card on the board.
    Card {
        /// Its work-graph id.
        id: String,
        /// Its title.
        title: String,
        /// Its column.
        column: String,
        /// Whether it is archived; offered so only when the request asked.
        archived: bool,
    },
    /// A comment, question, answer or outcome on the card `in_card` names,
    /// or, searched across the board, on any card the writer may see.
    Comment {
        /// Its work-graph id.
        id: String,
        /// The work-graph id of the card it is on.
        card_id: String,
        /// `comment`, `question`, `answer` or `outcome`.
        entry: String,
        /// Who wrote it.
        author: String,
        /// Its first line, as the picker shows it.
        first_line: String,
        /// Searched across the board: the whole title of the card it is on.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        card_title: Option<String>,
        /// Searched across the board: the card it is on is archived. Sent
        /// only when true.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        card_archived: bool,
        /// Searched across the board: the first whole line of its text, as
        /// written, that holds a typed word; absent when that is its first
        /// line or no line holds one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        matched_line: Option<String>,
    },
}

/// One page of what the picker may offer in one mode: "showing
/// `items.len()` of `total`".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkCandidates {
    /// The mode asked for; every item is of its kind.
    pub mode: LinkMode,
    /// This page, the best match first.
    pub items: Vec<LinkCandidate>,
    /// Where this page starts among all that match.
    pub start: u64,
    /// How many match in all; absent for comments searched across the
    /// board, whose search stops at a full page and never counts them all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
    /// Where the next page starts; absent on the last page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<u64>,
    /// The open project whose files are offered; absent when none is open,
    /// so no file is offered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
}

/// How well `query` names a candidate, best first: its name starts with the
/// query, its name holds it, or only `other` (a file's folder, an entry's
/// writer) does. `None` when nothing matches. An empty query matches all
/// alike, so the list keeps its own order.
fn rank(query: &str, name: &str, other: &str) -> Option<u8> {
    if query.is_empty() {
        return Some(0);
    }
    let name = name.to_lowercase();
    if name.starts_with(query) {
        Some(0)
    } else if name.contains(query) {
        Some(1)
    } else if other.to_lowercase().contains(query) {
        Some(2)
    } else {
        None
    }
}

/// How well `query`, already trimmed and lower-cased, names a card by its
/// title, best first: the title starts with the query (0), holds it unbroken
/// (1), or holds its words, in the typed order (2) or in any order (3). A
/// word matches a title word it equals; the last word may also be just the
/// start of one, as it is still being typed. Title words split at anything
/// that is not a letter or a digit. `None` when nothing matches. An empty
/// query matches all alike, so the list keeps its own order.
fn rank_title(query: &str, title: &str) -> Option<u8> {
    if let Some(at) = rank(query, title, "") {
        return Some(at);
    }
    let typed: Vec<&str> = query.split_whitespace().collect();
    let lower = title.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let last = typed.len().checked_sub(1)?;
    let fits = |i: usize, word: &str| {
        if i == last {
            word.starts_with(typed[i])
        } else {
            word == typed[i]
        }
    };
    if !(0..typed.len()).all(|i| words.iter().any(|w| fits(i, w))) {
        return None;
    }
    // The earliest fitting word for each typed word, left to right, finds
    // the typed order whenever the title holds it.
    let mut from = 0;
    let in_order = (0..typed.len()).all(|i| {
        let found = words[from..].iter().position(|w| fits(i, w));
        found.inspect(|at| from += at + 1).is_some()
    });
    Some(if in_order { 2 } else { 3 })
}

/// The candidates that match, best match first; equal matches keep their
/// order.
fn ranked(mut group: Vec<(u8, LinkCandidate)>) -> Vec<LinkCandidate> {
    group.sort_by_key(|(rank, _)| *rank);
    group.into_iter().map(|(_, c)| c).collect()
}

/// One page of what the picker may offer for `request`, in its one mode: the
/// open project's files, the board's cards, or the entries on the card
/// `in_card` names, or without it, on every card, by their words. A card in a
/// private column, and the entries on one, are
/// offered only while writing on a private card, so a private title or text
/// never lands in text others read.
///
/// # Errors
/// [`LinksError`] naming the refusal.
pub async fn link_candidates(
    work: &WorkGraph,
    settings: &SettingsDb,
    request: LinkCandidatesRequest,
) -> Result<LinkCandidates, LinksError> {
    if request.limit == 0 {
        return Err(LinksError::EmptyPage);
    }
    let query = request.query.trim().to_lowercase();
    let columns = hylla_work::board_columns(settings).await?;
    let here: Option<KanbanFreeCard> = match &request.card_id {
        Some(card_id) => Some(free_card(work, card_id).await?),
        None => None,
    };
    // Offered is only what every reader of the text being written sees: the
    // one access check decides, before any target is read.
    let sight = Sight::of_text_in(
        here.as_ref()
            .map(|card| card.column.as_str())
            .or(request.column.as_deref()),
        &columns,
    );

    let (all, project) = match request.mode {
        LinkMode::File => {
            // A project file is seen by where it lives, so no board row is read.
            let view = work.sight_head_at(&[], work.high_water().await?).await?;
            file_candidates(work, settings, &view, &sight, &query).await?
        }
        LinkMode::Card => {
            declared(request.in_column.as_ref(), &columns)?;
            // Each card's own row holds its place and title, so no thread,
            // receipt or closed version is read.
            let places = work.card_places_at(work.high_water().await?).await?;
            let filter = CardFilter {
                in_column: request.in_column.as_deref(),
                archived: request.archived,
            };
            (
                card_candidates(places, &sight, &query, here.as_ref(), filter),
                None,
            )
        }
        LinkMode::Comment => {
            let Some(in_card) = request.in_card.as_deref() else {
                return crate::links_comments::comments_everywhere(
                    work, settings, &request, &sight, &columns,
                )
                .await;
            };
            // Said as a card that is not there, so the refusal shows nothing
            // a card the reader may not see holds.
            let not_there = || LinksError::NotACard {
                card_id: in_card.to_owned(),
            };
            let id = crate::parse_node_id(in_card).map_err(|_| not_there())?;
            // Only the named card's rows are read for its check.
            let view = work
                .sight_head_at(&[Subject::Card(&id)], work.high_water().await?)
                .await?;
            if !sight.sees_in(&view, None, Subject::Card(&id))? {
                return Err(not_there());
            }
            let card = match &here {
                Some(card) if card.id == in_card => card.clone(),
                _ => free_card(work, in_card).await?,
            };
            (comment_candidates(&card, &query), None)
        }
    };
    let total = all.len() as u64;
    let start = request.cursor.unwrap_or(0);
    if start > total || (start == total && total > 0) {
        return Err(LinksError::BadCursor {
            cursor: start,
            total,
        });
    }
    // Sized with `next` at its widest, so the page only shrinks once the
    // real `next` is known.
    let mut page = LinkCandidates {
        mode: request.mode,
        items: Vec::new(),
        start,
        total: Some(total),
        next: Some(total),
        project,
    };
    fill_page(
        &mut page,
        all.into_iter()
            .skip(usize::try_from(start).unwrap_or(usize::MAX))
            .take(request.limit as usize),
        page_room(settings).await?,
    )?;
    let end = start + page.items.len() as u64;
    page.next = (end < total).then_some(end);
    Ok(page)
}

/// Puts `items` on `page` in order while the page still fits `room`, the
/// bytes one answer frame carries, as `page` encodes now. `page.next` is
/// already at its widest, so the page only shrinks once the real one is set.
///
/// # Errors
/// [`LinksError::PageTooSmall`] when not even the first item fits.
pub(crate) fn fill_page(
    page: &mut LinkCandidates,
    items: impl Iterator<Item = LinkCandidate>,
    room: Option<usize>,
) -> Result<(), LinksError> {
    let mut size = encoded_len(page)?;
    for item in items {
        let grows = encoded_len(&item)? + usize::from(!page.items.is_empty());
        if let Some(room) = room
            && size + grows > room
        {
            if page.items.is_empty() {
                return Err(LinksError::PageTooSmall {
                    needs: size + grows,
                    room,
                });
            }
            break;
        }
        size += grows;
        page.items.push(item);
    }
    Ok(())
}

/// The board card `card_id`, refused unless it is one. The picker shows no
/// place, so its column's other cards are not read.
async fn free_card(work: &WorkGraph, card_id: &str) -> Result<KanbanFreeCard, LinksError> {
    kanban_card_unplaced(work, card_id)
        .await?
        .free_card
        .ok_or_else(|| LinksError::NotACard {
            card_id: card_id.to_owned(),
        })
}

/// The open project's files that match `query`, best first, and the
/// project; none when no project is open. A file in an attachments folder is
/// offered like any other, though git or a dot name leaves its folder out of
/// the project walk. Only files `sight` sees are offered, each asked before
/// it is listed.
async fn file_candidates(
    work: &WorkGraph,
    settings: &SettingsDb,
    view: &SightHead,
    sight: &Sight,
    query: &str,
) -> Result<(Vec<LinkCandidate>, Option<String>), LinksError> {
    let project = crate::attachment_save::open_project(work, settings)
        .await
        .map_err(|e| LinksError::Files {
            project: String::new(),
            reason: e.to_string(),
        })?
        .project;
    let mut files = Vec::new();
    if let Some(project) = &project {
        let folders = hylla_work::new_file::declared_attachment_folders(settings, project).await?;
        let folders = folders
            .inside()
            .iter()
            .map(|f| camino::Utf8PathBuf::from_path_buf(f.clone()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|f| LinksError::Files {
                project: project.clone(),
                reason: format!("an attachments folder is not UTF-8: {}", f.display()),
            })?;
        let root = camino::Utf8PathBuf::from(project.as_str());
        let listed = tokio::task::spawn_blocking(move || {
            let mut listed = std::collections::BTreeSet::new();
            listed.extend(hylla_ingest::project_files(&root)?);
            for folder in &folders {
                listed.extend(hylla_ingest::folder_files(&root, folder)?);
            }
            Ok::<_, hylla_ingest::WalkError>(listed)
        })
        .await
        .map_err(|e| LinksError::Files {
            project: project.clone(),
            reason: e.to_string(),
        })?
        .map_err(|e| LinksError::Files {
            project: project.clone(),
            reason: e.to_string(),
        })?;
        let mut group = Vec::new();
        for rel in listed {
            let Some(at) = rank(query, rel.file_name().unwrap_or_default(), rel.as_str()) else {
                continue;
            };
            let path = camino::Utf8Path::new(project).join(&rel);
            if !sight.sees_in(view, None, Subject::ProjectFile)? {
                continue;
            }
            group.push((
                at,
                LinkCandidate::File {
                    path: path.into_string(),
                    relative: rel.into_string(),
                },
            ));
        }
        files = ranked(group);
    }
    Ok((files, project))
}

/// Which cards card mode lists, and whose comments a search across the board
/// offers, as the request asked.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CardFilter<'a> {
    /// Only this column's cards; `None` for every column.
    pub(crate) in_column: Option<&'a str>,
    /// Archived cards too.
    pub(crate) archived: bool,
}

/// The column of the card at `place` when `filter` keeps it and `sight` sees
/// it; `None` otherwise. A run's card has no column of its own, so it is
/// never offered. The card's own column is all `Sight::sees` reads of a card.
pub(crate) fn offered_column<'p>(
    place: &'p hylla_storage::WorkCardPlace,
    sight: &Sight,
    filter: CardFilter<'_>,
) -> Option<&'p str> {
    if place.archived && !filter.archived {
        return None;
    }
    let column = place.column.as_deref()?;
    if filter.in_column.is_some_and(|only| only != column) {
        return None;
    }
    sight
        .sees_place(Place::Card {
            column: Some(column),
        })
        .then_some(column)
}

/// The refusal of `in_column` when the board declares no column of that name.
pub(crate) fn declared(
    in_column: Option<&String>,
    columns: &hylla_work::BoardColumns,
) -> Result<(), LinksError> {
    match in_column {
        Some(column) if !columns.list().iter().any(|c| c.name == *column) => {
            Err(LinksError::NotAColumn {
                column: column.clone(),
            })
        }
        _ => Ok(()),
    }
}

/// The cards in `places` that `filter` keeps and whose titles match `query`
/// by [`rank_title`]: best match first, then cards on the board before
/// archived ones, then by title. Never `here`, the card being written on, and
/// only those `sight` sees, archived or not, each asked before its title is
/// matched.
fn card_candidates(
    places: Vec<hylla_storage::WorkCardPlace>,
    sight: &Sight,
    query: &str,
    here: Option<&KanbanFreeCard>,
    filter: CardFilter<'_>,
) -> Vec<LinkCandidate> {
    let mut cards: Vec<(u8, bool, String, String, String)> = Vec::new();
    for place in places {
        // A link from a card to itself goes nowhere it is not already.
        if here.is_some_and(|h| h.id == place.id.as_str()) {
            continue;
        }
        let Some(column) = offered_column(&place, sight, filter).map(str::to_owned) else {
            continue;
        };
        let title = place.title.unwrap_or_default();
        if let Some(at) = rank_title(query, &title) {
            cards.push((
                at,
                place.archived,
                title,
                place.id.as_str().to_owned(),
                column,
            ));
        }
    }
    cards.sort();
    cards
        .into_iter()
        .map(|(_, archived, title, id, column)| LinkCandidate::Card {
            id,
            title,
            column,
            archived,
        })
        .collect()
}

/// The entries on `card` that match `query`, best first: its comments, each
/// question with its answers, and its outcomes, each naming the card.
fn comment_candidates(card: &KanbanFreeCard, query: &str) -> Vec<LinkCandidate> {
    // As the reader sees it render: a link or a mention is its words, never
    // its `./ref/<key>`.
    let first_line = |text: &str| hylla_work::plain_words(text.lines().next().unwrap_or_default());
    let entry = |e: &KanbanEntry, kind: &str| LinkCandidate::Comment {
        id: e.id.clone(),
        card_id: card.id.clone(),
        entry: kind.to_owned(),
        author: e.author.clone(),
        first_line: first_line(&e.body),
        card_title: None,
        card_archived: false,
        matched_line: None,
    };
    let mut entries: Vec<LinkCandidate> = Vec::new();
    for c in &card.comments {
        entries.push(entry(c, "comment"));
    }
    for q in &card.questions {
        entries.push(LinkCandidate::Comment {
            id: q.id.clone(),
            card_id: card.id.clone(),
            entry: "question".to_owned(),
            author: q.author.clone(),
            first_line: q
                .title
                .as_deref()
                .map_or_else(|| first_line(&q.body), hylla_work::plain_words),
            card_title: None,
            card_archived: false,
            matched_line: None,
        });
        for a in &q.answers {
            entries.push(entry(a, "answer"));
        }
    }
    for o in &card.outcomes {
        entries.push(entry(o, "outcome"));
    }
    ranked(
        entries
            .into_iter()
            .filter_map(|c| match &c {
                LinkCandidate::Comment {
                    first_line, author, ..
                } => Some((rank(query, first_line, author)?, c)),
                _ => None,
            })
            .collect(),
    )
}

/// The most bytes one page may encode to: what one answer frame of the
/// declared phone link carries, so any page the phone asks for crosses
/// whole. `None` when no phone link is declared, where no frame bounds an
/// answer and `limit` alone sizes the page.
pub(crate) async fn page_room(settings: &SettingsDb) -> Result<Option<usize>, LinksError> {
    Ok(settings.phone_link_as_launched().await?.map(|link| {
        usize::try_from(
            link.tuning
                .max_frame_bytes
                .saturating_sub(hylla_settings::ANSWER_HEAD_BYTES),
        )
        .unwrap_or(usize::MAX)
    }))
}

/// The JSON length of `value`, as the page is sent.
fn encoded_len(value: &impl Serialize) -> Result<usize, LinksError> {
    serde_json::to_vec(value)
        .map(|bytes| bytes.len())
        .map_err(|e| LinksError::Encode {
            reason: e.to_string(),
        })
}

/// What one linked file on a card reads as today.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkFileStatus {
    /// The attachment's work-graph id.
    pub attachment_id: String,
    /// Whether today's file differs from the pinned one; absent when the
    /// owner has not trusted the file, since nothing is read before that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed: Option<Changed>,
    /// The owner has not trusted the file: nothing was read for it.
    pub trust_required: bool,
}

/// Every linked file on a card, as it reads today.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkStatus {
    /// Each file a link pinned, in the card's thread order.
    pub files: Vec<LinkFileStatus>,
}

/// Whether each file linked on `card_id` changed since its link: computed
/// now, never stored. A file the owner has not trusted is not read
/// at all; for the rest, one open per repository and one tree lookup per
/// file in the head of its own branch, with no file read. A file pinned by
/// its bytes reports `not_tracked` with nothing read.
///
/// # Errors
/// [`LinksError::NotACard`], or a read failure.
pub async fn link_status(
    work: &WorkGraph,
    settings: &SettingsDb,
    card_id: &str,
) -> Result<LinkStatus, LinksError> {
    let not_a_card = || LinksError::NotACard {
        card_id: card_id.to_owned(),
    };
    let id = crate::parse_node_id(card_id).map_err(|_| not_a_card())?;
    match work.node(&id).await {
        Ok(node) if node.kind == hylla_work::WorkNodeKind::Card => {}
        Ok(_) | Err(WorkError::Storage(hylla_storage::StorageError::NodeNotFound { .. })) => {
            return Err(not_a_card());
        }
        Err(other) => return Err(other.into()),
    }
    let mut ids = Vec::new();
    let mut trusted = Vec::new();
    let mut files = Vec::new();
    for node in work.card_files(&id).await? {
        let file = file_of(&node)?;
        if file.pinned().is_none() {
            continue;
        }
        let trust = settings.file_open_trust(file.path(), file.sha256()).await?;
        ids.push(node.id.as_str().to_owned());
        trusted.push(trust == FileTrust::Trusted);
        if trust == FileTrust::Trusted {
            files.push(file.clone());
        }
    }
    let changes = tokio::task::spawn_blocking(move || hylla_work::changes_since(&files))
        .await
        .map_err(|e| {
            LinksError::Work(WorkError::AttachmentPath {
                path: String::new(),
                reason: format!("the compare stopped: {e}"),
            })
        })?;
    let mut changes = changes.into_iter();
    Ok(LinkStatus {
        files: ids
            .into_iter()
            .zip(trusted)
            .map(|(attachment_id, trusted)| LinkFileStatus {
                attachment_id,
                changed: if trusted {
                    changes.next().flatten()
                } else {
                    None
                },
                trust_required: !trusted,
            })
            .collect(),
    })
}

#[cfg(test)]
#[path = "links_comments_cost_tests.rs"]
mod comments_cost_tests;
#[cfg(test)]
#[path = "links_comments_tests.rs"]
mod comments_tests;
#[cfg(test)]
#[path = "links_filter_tests.rs"]
mod filter_tests;
#[cfg(test)]
#[path = "links_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "links_words_tests.rs"]
mod words_tests;
