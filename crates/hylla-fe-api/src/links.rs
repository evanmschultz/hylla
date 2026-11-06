//! What the `[[` picker offers, one mode at a time (DL-687), page by page with
//! its total said, and what each linked file on a card reads as today.
//!
//! The picker's answer is drained by cursor: every page says where it starts,
//! how many candidates match in all, and where the next page starts, so a
//! page that holds fewer than match is never mistaken for all of them.

use hylla_model::{NodeId, Snapshot};
use hylla_settings::{FileTrust, SettingsDb, SettingsError};
use hylla_work::{
    Changed, Sight, Subject, WorkEdgeKind, WorkError, WorkGraph, WorkHead, WorkNode, WorkNodeKind,
};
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
    /// Comment mode lists the entries of one card, and none was named.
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

/// Which one kind of thing the picker shows (DL-687 item 2): its modes are
/// never mixed in one list. People are picked with "@", never here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkMode {
    /// Files in the open project.
    File,
    /// Cards on the board.
    Card,
    /// Comments, questions, answers and outcomes on one card, `in_card`.
    Comment,
}

/// The picker asks for one page of what it may offer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkCandidatesRequest {
    /// The one kind of thing this page offers.
    pub mode: LinkMode,
    /// In comment mode, the card whose entries are offered, as a file's
    /// lines are chosen inside the file (DL-687 item 3); ignored otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_card: Option<String>,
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
    /// A comment, question, answer or outcome on the card `in_card` names.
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
    /// How many match in all.
    pub total: u64,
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

/// The candidates that match, best match first; equal matches keep their
/// order.
fn ranked(mut group: Vec<(u8, LinkCandidate)>) -> Vec<LinkCandidate> {
    group.sort_by_key(|(rank, _)| *rank);
    group.into_iter().map(|(_, c)| c).collect()
}

/// One page of what the picker may offer for `request`, in its one mode: the
/// open project's files, the board's cards, or the entries on the card
/// `in_card` names. A card in a private column, and the entries on one, are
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
    // one access check decides, before any target is read (DL-691 item 3).
    let sight = Sight::of_text_in(
        here.as_ref()
            .map(|card| card.column.as_str())
            .or(request.column.as_deref()),
        &columns,
    );
    // One pin for every read of this page, so each mode reads one board and
    // only the rows its own candidates need.
    let at = work.high_water().await?;

    let (all, project) = match request.mode {
        LinkMode::File => file_candidates(work, settings, at, &sight, &query).await?,
        LinkMode::Card => {
            let declared: Vec<String> = columns.list().iter().map(|c| c.name.clone()).collect();
            let open = sight.open_cards_at(work, &declared, at).await?;
            (card_candidates(open, &query, here.as_ref()), None)
        }
        LinkMode::Comment => {
            let in_card = request.in_card.as_deref().ok_or(LinksError::NoCardChosen)?;
            // Said as a card that is not there, so the refusal shows nothing
            // a card the reader may not see holds.
            let not_there = || LinksError::NotACard {
                card_id: in_card.to_owned(),
            };
            let id = crate::parse_node_id(in_card).map_err(|_| not_there())?;
            if !sight.sees_at(work, at, None, Subject::Card(&id)).await? {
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
    let room = page_room(settings).await?;
    // Sized with `next` at its widest, so the page only shrinks once the
    // real `next` is known.
    let mut page = LinkCandidates {
        mode: request.mode,
        items: Vec::new(),
        start,
        total,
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

/// The board card `card_id`, refused unless it is one.
async fn free_card(work: &WorkGraph, card_id: &str) -> Result<KanbanFreeCard, LinksError> {
    kanban_card(work, card_id)
        .await?
        .free_card
        .ok_or_else(|| LinksError::NotACard {
            card_id: card_id.to_owned(),
        })
}

/// The open project's files that match `query`, best first, and the
/// project; none when no project is open. A file in an attachments folder is
/// offered like any other, though git or a dot name leaves its folder out of
/// the project walk. Only files `sight` sees are offered: every project file
/// lives in one place, so the check is asked once, before any is listed.
async fn file_candidates(
    work: &WorkGraph,
    settings: &SettingsDb,
    at: Snapshot,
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
    let seen = sight.sees_at(work, at, None, Subject::ProjectFile).await?;
    if let Some(project) = project.as_ref().filter(|_| seen) {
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

/// The open cards that match `query`, best first, never `here`, the card
/// being written on. `open` holds only the cards the reader sees
/// ([`Sight::open_cards_at`]), each asked before its title was read.
fn card_candidates(
    open: Vec<WorkNode>,
    query: &str,
    here: Option<&KanbanFreeCard>,
) -> Vec<LinkCandidate> {
    let mut cards: Vec<(u8, String, String, String)> = Vec::new();
    for c in open {
        // A link from a card to itself goes nowhere it is not already.
        if here.is_some_and(|h| h.id == c.id.as_str()) || c.archived {
            continue;
        }
        let Some(column) = c.column else { continue };
        let title = c.title.unwrap_or_default();
        if let Some(at) = rank(query, &title, "") {
            cards.push((at, title, c.id.as_str().to_owned(), column));
        }
    }
    cards.sort();
    cards
        .into_iter()
        .map(|(_, title, id, column)| LinkCandidate::Card { id, title, column })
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
    // The card's own thread, read together at one pin: no other card's row,
    // and no round trip per entry.
    let at = work.high_water().await?;
    if work.card_at(&id, at).await?.is_none() {
        return Err(not_a_card());
    }
    let head = work.card_thread_head_at(&id, at).await?;
    let mut ids = Vec::new();
    let mut trusted = Vec::new();
    let mut files = Vec::new();
    for node in thread_files(&head, &id)? {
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

/// The files on `card` and on each entry of its thread, in thread order: the
/// card's own, then each entry's, an answer's before its question's.
fn thread_files(head: &WorkHead, card: &NodeId) -> Result<Vec<WorkNode>, WorkError> {
    let mut thread = vec![card.clone()];
    for entry in head.sources_into(card, WorkEdgeKind::On) {
        if WorkNodeKind::of_id(&entry) == Some(WorkNodeKind::Question) {
            thread.extend(head.sources_into(&entry, WorkEdgeKind::Answers));
        }
        thread.push(entry);
    }
    let mut files = Vec::new();
    for on in &thread {
        files.extend(head.attachments_of(on)?);
    }
    Ok(files)
}

#[cfg(test)]
#[path = "links_tests.rs"]
mod tests;

/// What the picker and a card's link status read, counted on a real
/// `work.db` file beside a growing board.
#[cfg(test)]
mod read_cost_tests {
    use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
    use hylla_ingest::testing::git_repo::GitRepo;
    use hylla_work::{Author, NewWorkNode};

    use super::*;
    use crate::card_write::{card_comment, card_create};
    use crate::dto::{
        CardCommentRequest, CardCreateRequest, LinkLines, LinkRequest, LinkRequestTarget,
    };

    struct World {
        _data: tempfile::TempDir,
        _project: tempfile::TempDir,
        repo: GitRepo,
        work: WorkGraph,
        settings: SettingsDb,
        made: usize,
    }

    /// A file-backed board, so its reads are counted, and an open project
    /// apart from Hylla's own data folder.
    async fn world() -> World {
        let data = tempfile::tempdir().expect("data folder");
        let project = tempfile::tempdir().expect("project folder");
        let root = std::fs::canonicalize(project.path())
            .expect("canonical")
            .join("project");
        std::fs::create_dir(&root).expect("project");
        let repo = GitRepo::init(&root);
        let files: [(&str, &[u8]); 2] = [
            ("src/lib.rs", b"line 1\nline 2\nline 3\n"),
            ("README.md", b"# Read\n"),
        ];
        repo.commit("main", None, &files);
        repo.checkout("main", &files);
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("write policy"));
        cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits"));
        let path =
            camino::Utf8PathBuf::from_path_buf(data.path().join("work.db")).expect("utf8 path");
        let work = WorkGraph::open_at(&path, &cascade)
            .await
            .expect("file work graph");
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_attachment_limits()
            .await
            .expect("limits");
        settings
            .seed_default_attachment_folder()
            .await
            .expect("folder");
        settings
            .board_recipients_set(&hylla_settings::BoardRecipients {
                default: vec!["planner".to_owned()],
            })
            .await
            .expect("recipients");
        settings
            .vocab_column_declare("todo", 1000)
            .await
            .expect("todo");
        settings
            .open_project_set(Some(root.to_str().expect("utf8")))
            .await
            .expect("open project");
        World {
            _data: data,
            _project: project,
            repo,
            work,
            settings,
            made: 0,
        }
    }

    fn person() -> Author {
        Author::new("developer").expect("author")
    }

    impl World {
        async fn card(&self, key: &str) -> String {
            card_create(
                &self.work,
                &self.settings,
                &person(),
                CardCreateRequest {
                    key: key.to_owned(),
                    title: format!("Card {key}"),
                    body: String::new(),
                    column: "todo".to_owned(),
                    to: Some(vec!["planner".to_owned()]),
                    attachments: Vec::new(),
                    links: Vec::new(),
                },
            )
            .await
            .expect("card")
            .card_id
        }

        /// Other cards, each with a thread, until there are `upto`.
        async fn others(&mut self, upto: usize) {
            for index in self.made..upto {
                let other = self.card(&format!("other-{index}")).await;
                let other = crate::parse_node_id(&other).expect("other id");
                for entry in 0..2 {
                    self.work
                        .create(
                            NewWorkNode {
                                kind: WorkNodeKind::Comment,
                                key: format!("other-thread-{index}-{entry}"),
                                author: Author::new(format!("writer-{index}")).expect("writer"),
                                body: "Another card's thread. ".repeat(32),
                                to: vec!["planner".to_owned()],
                            },
                            &[(WorkEdgeKind::On, other.clone())],
                        )
                        .await
                        .expect("other thread entry");
                }
            }
            self.made = self.made.max(upto);
        }

        fn rows(&self) -> u64 {
            self.work
                .reader_payload_row_count()
                .expect("real adapter observer")
        }

        async fn pick(&self, mode: LinkMode, here: &str) -> LinkCandidates {
            link_candidates(
                &self.work,
                &self.settings,
                LinkCandidatesRequest {
                    mode,
                    in_card: Some(here.to_owned()),
                    card_id: Some(here.to_owned()),
                    column: None,
                    query: String::new(),
                    cursor: None,
                    limit: 50,
                },
            )
            .await
            .expect("a page")
        }
    }

    /// Asserts every measured row count equals the one beside no other card.
    fn flat(what: &str, measured: &[(usize, u64)]) {
        let (_, alone) = measured[0];
        for &(unrelated, rows) in measured {
            assert_eq!(
                rows, alone,
                "beside {unrelated} other cards {what} read {rows} rows; \
                 beside none it read {alone}: {measured:?}"
            );
        }
    }

    /// A file pick and a comment pick read only the card being written on,
    /// never another card's row, so each keystroke costs the same on a board
    /// of any size.
    #[tokio::test]
    async fn a_file_or_comment_pick_reads_no_row_of_another_card() {
        let mut w = world().await;
        let here = w.card("here").await;
        card_comment(
            &w.work,
            &w.settings,
            &person(),
            CardCommentRequest {
                card_id: here.clone(),
                key: "said".to_owned(),
                text: "Something to link to.".to_owned(),
                to: Some(vec!["planner".to_owned()]),
                attachments: Vec::new(),
                markups: Vec::new(),
                label: None,
                links: Vec::new(),
            },
        )
        .await
        .expect("comment");
        let mut files = Vec::new();
        let mut comments = Vec::new();
        for unrelated in [0, 16, 64] {
            w.others(unrelated).await;
            let before = w.rows();
            let page = w.pick(LinkMode::File, &here).await;
            files.push((unrelated, w.rows() - before));
            assert!(!page.items.is_empty(), "the project's files are offered");
            let before = w.rows();
            let page = w.pick(LinkMode::Comment, &here).await;
            comments.push((unrelated, w.rows() - before));
            assert_eq!(page.items.len(), 1, "the one comment: {page:?}");
        }
        flat("a file pick", &files);
        flat("a comment pick", &comments);
    }

    /// A card pick runs on every query that rests, so it reads each open card's
    /// own row once and nothing of any thread: one more open card costs exactly
    /// one more row, and its thread costs no edge at all.
    #[tokio::test]
    async fn a_card_pick_reads_one_row_per_open_card_and_no_thread() {
        let mut w = world().await;
        let here = w.card("here").await;
        let edges = |w: &World| {
            w.work
                .reader_edge_row_count()
                .expect("real adapter observer")
        };
        let mut rows = Vec::new();
        let mut edge_rows = Vec::new();
        for unrelated in [0, 16, 64] {
            w.others(unrelated).await;
            let (before, edges_before) = (w.rows(), edges(&w));
            let page = w.pick(LinkMode::Card, &here).await;
            rows.push((unrelated, w.rows() - before));
            edge_rows.push((unrelated, edges(&w) - edges_before));
            assert_eq!(
                page.total, unrelated as u64,
                "every other open card is offered, never the one written on: {page:?}"
            );
        }
        let (_, alone) = rows[0];
        for &(unrelated, read) in &rows {
            assert_eq!(
                read,
                alone + unrelated as u64,
                "beside {unrelated} other cards a card pick read {read} rows; \
                 beside none it read {alone}, so not one row per card: {rows:?}"
            );
        }
        flat("a card pick's edges", &edge_rows);
    }

    /// A card's link status reads its own thread and files, and no row of
    /// another card, however many there are.
    #[tokio::test]
    async fn a_cards_link_status_reads_no_row_of_another_card() {
        let mut w = world().await;
        let card = w.card("status").await;
        card_comment(
            &w.work,
            &w.settings,
            &person(),
            CardCommentRequest {
                card_id: card.clone(),
                key: "linked".to_owned(),
                text: "[lines](./ref/r1)".to_owned(),
                to: Some(vec!["planner".to_owned()]),
                attachments: Vec::new(),
                markups: Vec::new(),
                label: None,
                links: vec![LinkRequest {
                    key: "r1".to_owned(),
                    target: LinkRequestTarget::File {
                        path: w
                            .repo
                            .root()
                            .join("src/lib.rs")
                            .to_str()
                            .expect("utf8")
                            .to_owned(),
                        lines: Some(LinkLines { start: 1, end: 2 }),
                        branch: None,
                    },
                }],
            },
        )
        .await
        .expect("comment with a file link");
        let mut measured = Vec::new();
        for unrelated in [0, 16, 64] {
            w.others(unrelated).await;
            let before = w.rows();
            let status = link_status(&w.work, &w.settings, &card)
                .await
                .expect("status");
            measured.push((unrelated, w.rows() - before));
            assert_eq!(status.files.len(), 1, "the one linked file: {status:?}");
        }
        flat("a card's link status", &measured);
    }
}
