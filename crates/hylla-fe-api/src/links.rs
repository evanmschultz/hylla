//! What the `[[` picker offers, page by page with its total said, and what
//! each linked file on a card reads as today.
//!
//! The picker's answer is drained by cursor: every page says where it starts,
//! how many candidates match in all, and where the next page starts, so a
//! page that holds fewer than match is never mistaken for all of them.

use hylla_settings::{BoardNames, FileTrust, SettingsDb, SettingsError};
use hylla_work::{Changed, WorkError, WorkGraph};
use serde::{Deserialize, Serialize};

use crate::dto::{KanbanEntry, KanbanFreeCard};
use crate::work_board::{KanbanBoardError, file_of, kanban_card};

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

/// The picker asks for one page of what it may offer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkCandidatesRequest {
    /// The card being written on; absent while a new card is written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card_id: Option<String>,
    /// The column a new card is being made in, which decides whether cards
    /// in private columns are offered; ignored when `card_id` names a card.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<String>,
    /// What the person typed after `[[`; matched case-blind anywhere in a
    /// candidate's name. Empty offers everything.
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
    },
    /// A comment, question, answer or outcome on the card being written on.
    Comment {
        /// Its work-graph id.
        id: String,
        /// `comment`, `question`, `answer` or `outcome`.
        entry: String,
        /// Who wrote it.
        author: String,
        /// Its first line, as the picker shows it.
        first_line: String,
    },
    /// A person or an agent on the card before the item being written.
    Person {
        /// The name they go by now, which a pick writes; an older name of
        /// theirs finds this row as a search word, never a row of its own.
        name: String,
        /// Their board identity; absent when no id is known for the name,
        /// which the picker says rather than offering it silently.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// Why they are on the card: `made the card`, `wrote here` or
        /// `sent to`, each at most once, in that order.
        why: Vec<String>,
    },
}

/// How many candidates match in each group, so a page that shows some of a
/// group never reads as all of it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkCounts {
    /// People and agents on the card.
    pub people: u64,
    /// Entries on the card.
    pub comments: u64,
    /// Cards on the board.
    pub cards: u64,
    /// Files in the open project.
    pub files: u64,
}

/// One page of what the picker may offer: "showing `items.len()` of
/// `total`".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkCandidates {
    /// This page. The groups take turns, people first, then the card's
    /// entries, cards and files, so every group that matches is on the first
    /// page however many files a project holds; within a group the best
    /// match comes first.
    pub items: Vec<LinkCandidate>,
    /// Where this page starts among all that match.
    pub start: u64,
    /// How many match in all.
    pub total: u64,
    /// How many match in each group; they add up to `total`.
    pub counts: LinkCounts,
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
/// writer, a person's old names) does. `None` when nothing matches. An empty query matches all
/// alike, so the group keeps its own order.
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

/// The candidates that match, best match first; equal matches keep their
/// order.
fn ranked(mut group: Vec<(u8, LinkCandidate)>) -> Vec<LinkCandidate> {
    group.sort_by_key(|(rank, _)| *rank);
    group.into_iter().map(|(_, c)| c).collect()
}

/// `groups` taking turns, one candidate each per turn, a group that runs
/// out dropping from the turns. Any prefix holds every group that has
/// candidates left, so however small a page the limit or the phone's frame
/// makes, the first one shows each group; the order does not depend on the
/// page size, so the cursor stays one place in one list.
fn in_turns(groups: Vec<Vec<LinkCandidate>>) -> Vec<LinkCandidate> {
    let total = groups.iter().map(Vec::len).sum();
    let mut groups: Vec<_> = groups.into_iter().map(Vec::into_iter).collect();
    let mut out = Vec::with_capacity(total);
    while out.len() < total {
        for group in &mut groups {
            out.extend(group.next());
        }
    }
    out
}

/// One page of what the picker may offer for `request`: the open project's
/// files, the board's cards, the entries on the card being written on, and
/// the people on it before this item, since only they may be tagged. A card
/// in a private column is offered only while writing on a private card, so
/// a private title never lands in text others read.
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
        Some(card_id) => Some(kanban_card(work, card_id).await?.free_card.ok_or_else(|| {
            LinksError::NotACard {
                card_id: card_id.clone(),
            }
        })?),
        None => None,
    };
    let private_here = match (&here, &request.column) {
        (Some(card), _) => columns.is_private(&card.column),
        (None, Some(column)) => columns.is_private(column),
        (None, None) => false,
    };

    let project = crate::attachment_save::open_project(work, settings)
        .await
        .map_err(|e| LinksError::Files {
            project: String::new(),
            reason: e.to_string(),
        })?
        .project;
    let mut files = Vec::new();
    if let Some(project) = &project {
        let root = camino::Utf8PathBuf::from(project.as_str());
        let listed = tokio::task::spawn_blocking(move || hylla_ingest::project_files(&root))
            .await
            .map_err(|e| LinksError::Files {
                project: project.clone(),
                reason: e.to_string(),
            })?
            .map_err(|e| LinksError::Files {
                project: project.clone(),
                reason: e.to_string(),
            })?;
        files = ranked(
            listed
                .into_iter()
                .filter_map(|rel| {
                    let at = rank(&query, rel.file_name().unwrap_or_default(), rel.as_str())?;
                    Some((
                        at,
                        LinkCandidate::File {
                            path: camino::Utf8Path::new(project).join(&rel).into_string(),
                            relative: rel.into_string(),
                        },
                    ))
                })
                .collect(),
        );
    }

    let mut cards: Vec<(u8, String, String, String)> = work
        .nodes_of(hylla_work::WorkNodeKind::Card)
        .await?
        .into_iter()
        .filter(|c| !c.archived)
        // A link from a card to itself goes nowhere it is not already.
        .filter(|c| here.as_ref().is_none_or(|h| h.id != c.id.as_str()))
        .filter_map(|c| {
            let column = c.column?;
            let title = c.title.unwrap_or_default();
            Some((
                rank(&query, &title, "")?,
                title,
                c.id.as_str().to_owned(),
                column,
            ))
        })
        .filter(|(_, _, _, column)| private_here || !columns.is_private(column))
        .collect();
    cards.sort();
    let cards: Vec<LinkCandidate> = cards
        .into_iter()
        .map(|(_, title, id, column)| LinkCandidate::Card { id, title, column })
        .collect();

    let mut comments = Vec::new();
    let mut people = Vec::new();
    if let Some(card) = &here {
        let entry = |e: &KanbanEntry, kind: &str| LinkCandidate::Comment {
            id: e.id.clone(),
            entry: kind.to_owned(),
            author: e.author.clone(),
            first_line: e.body.lines().next().unwrap_or_default().to_owned(),
        };
        let mut entries: Vec<LinkCandidate> = Vec::new();
        for c in &card.comments {
            entries.push(entry(c, "comment"));
        }
        for q in &card.questions {
            entries.push(LinkCandidate::Comment {
                id: q.id.clone(),
                entry: "question".to_owned(),
                author: q.author.clone(),
                first_line: q
                    .title
                    .clone()
                    .unwrap_or_else(|| q.body.lines().next().unwrap_or_default().to_owned()),
            });
            for a in &q.answers {
                entries.push(entry(a, "answer"));
            }
        }
        for o in &card.outcomes {
            entries.push(entry(o, "outcome"));
        }
        comments = ranked(
            entries
                .into_iter()
                .filter_map(|c| match &c {
                    LinkCandidate::Comment {
                        first_line, author, ..
                    } => Some((rank(&query, first_line, author)?, c)),
                    _ => None,
                })
                .collect(),
        );
        let names = settings.board_names().await?;
        let card_id = crate::parse_node_id(&card.id).map_err(|_| LinksError::NotACard {
            card_id: card.id.clone(),
        })?;
        // The ids the write checks a person link against, from the same rule,
        // keyed by the name each person goes by now.
        let ids = work.person_ids_on_card(&card_id, &names).await?;
        people = ranked(
            people_on(card, &names)
                .into_iter()
                .filter_map(|(name, why)| {
                    // An old name finds its person, never a row of its own.
                    let old_names = names.all_names_of(&name)[1..].join(" ");
                    Some((
                        rank(&query, &name, &old_names)?,
                        LinkCandidate::Person {
                            id: ids.get(&name).map(ToString::to_string),
                            name,
                            why,
                        },
                    ))
                })
                .collect(),
        );
    }

    let counts = LinkCounts {
        people: people.len() as u64,
        comments: comments.len() as u64,
        cards: cards.len() as u64,
        files: files.len() as u64,
    };
    let all = in_turns(vec![people, comments, cards, files]);
    let total = all.len() as u64;
    let start = request.cursor.unwrap_or(0);
    if start > total || (start == total && total > 0) {
        return Err(LinksError::BadCursor {
            cursor: start,
            total,
        });
    }
    let room = page_room(settings).await?;
    // Sized with `next` at its widest, so the page only shrinks once the
    // real `next` is known.
    let mut page = LinkCandidates {
        items: Vec::new(),
        start,
        total,
        counts,
        next: Some(total),
        project,
    };
    let mut size = encoded_len(&page)?;
    for item in all
        .into_iter()
        .skip(usize::try_from(start).unwrap_or(usize::MAX))
        .take(request.limit as usize)
    {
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
    let end = start + page.items.len() as u64;
    page.next = (end < total).then_some(end);
    Ok(page)
}

/// The most bytes one page may encode to: what one answer frame of the
/// declared phone link carries, so any page the phone asks for crosses
/// whole. `None` when no phone link is declared, where no frame bounds an
/// answer and `limit` alone sizes the page.
async fn page_room(settings: &SettingsDb) -> Result<Option<usize>, LinksError> {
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

/// Everyone on `card`, each once under the name they go by now, so an old
/// name and its current one are one person, in the order they first appear,
/// with why.
fn people_on(card: &KanbanFreeCard, names: &BoardNames) -> Vec<(String, Vec<String>)> {
    let mut people: Vec<(String, Vec<String>)> = Vec::new();
    let mut note = |name: &str, why: &str| {
        let name = names.current(name);
        let at = match people.iter().position(|(n, _)| n == name) {
            Some(at) => at,
            None => {
                people.push((name.to_owned(), Vec::new()));
                people.len() - 1
            }
        };
        if !people[at].1.iter().any(|w| w == why) {
            people[at].1.push(why.to_owned());
        }
    };
    note(&card.author, "made the card");
    for name in &card.to {
        note(name, "sent to");
    }
    let mut entry = |author: &str, to: &[String]| {
        note(author, "wrote here");
        for name in to {
            note(name, "sent to");
        }
    };
    for c in &card.comments {
        entry(&c.author, &c.to);
    }
    for q in &card.questions {
        entry(&q.author, &q.to);
        for a in &q.answers {
            entry(&a.author, &a.to);
        }
    }
    for o in &card.outcomes {
        entry(&o.author, &o.to);
    }
    for (_, why) in &mut people {
        why.sort_by_key(|w| match w.as_str() {
            "made the card" => 0,
            "wrote here" => 1,
            _ => 2,
        });
    }
    people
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
#[path = "links_tests.rs"]
mod tests;
