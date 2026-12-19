//! Every view a production sight check runs on answers as the whole board answers,
//! for every reader, and never looser for a subject its caller did not read it for.
//! An id is judged as what it names, whatever it is asked as, and a subject a view
//! holds no row for is never seen by an agent. Card
//! unsafe-sight-attachment-asked-as-entry-2026-11-12.
//!
//! A real `work.db` and a real `settings.db`.

use std::collections::BTreeSet;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::NodeId;
use hylla_settings::SettingsDb;
use hylla_work::{
    AttachPolicy, AttachmentFile, Author, BoardChange, ChangeLine, DeclaredColumns, EntryMeta,
    ItemLinks, LinkTarget, NewCard, NewLink, NewLinkTarget, NewWorkNode, Reader, Sight, Subject,
    WorkEdgeKind, WorkGraph, WorkHead, WorkNode, WorkNodeKind, board_columns,
};

const PRIVATE: &str = "ideas";

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

fn agent() -> Author {
    Author::new("orchestrator").expect("author")
}

/// A board with a private column holding every shape a sight check meets.
struct Board {
    _dir: tempfile::TempDir,
    _files: tempfile::TempDir,
    work: WorkGraph,
    settings: SettingsDb,
    columns: DeclaredColumns,
    /// Every card id, made or not, still on the board or not.
    cards: Vec<NodeId>,
    /// Every comment, question, answer and outcome id.
    entries: Vec<NodeId>,
    /// Every attachment id, the first on each card in the order made: the
    /// second is on the card in the private column.
    files: Vec<NodeId>,
    /// The cards still on the board.
    standing: Vec<NodeId>,
}

impl Board {
    // Box repeated fixture calls so their unoptimized callers do not reserve
    // stack space for a full write future at every await site.
    fn card(&self, key: &str, column: &str) -> impl Future<Output = WorkNode> {
        Box::pin(async move {
            self.work
                .create_card(
                    NewCard {
                        key: key.to_owned(),
                        author: agent(),
                        title: format!("Card {key}"),
                        column: column.to_owned(),
                        body: format!("text of {key}"),
                        to: Vec::new(),
                    },
                    &self.columns,
                )
                .await
                .expect("card")
        })
    }

    /// A run's step, which holds its column in its body.
    async fn step(&self, key: &str, column: &str) -> WorkNode {
        let run = self
            .work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Run,
                    key: format!("run-{key}"),
                    author: agent(),
                    body: "wf".to_owned(),
                    to: Vec::new(),
                },
                &[],
            )
            .await
            .expect("run");
        self.work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Card,
                    key: format!("run-{key}:{key}"),
                    author: agent(),
                    body: column.to_owned(),
                    to: Vec::new(),
                },
                &[(WorkEdgeKind::StepOf, run.id.clone())],
            )
            .await
            .expect("step")
    }

    async fn entry(
        &self,
        key: &str,
        kind: WorkNodeKind,
        edge: WorkEdgeKind,
        on: &NodeId,
    ) -> NodeId {
        self.work
            .create(
                NewWorkNode {
                    kind,
                    key: key.to_owned(),
                    author: agent(),
                    body: format!("{key} says"),
                    to: Vec::new(),
                },
                &[(edge, on.clone())],
            )
            .await
            .expect("entry")
            .id
    }

    /// A comment on `on` whose links name each of `targets`.
    async fn linking(&self, key: &str, on: &NodeId, targets: Vec<NewLinkTarget>) -> NodeId {
        let text = (0..targets.len())
            .map(|n| format!(" [link](./ref/l{n})"))
            .collect::<String>();
        let links = targets
            .into_iter()
            .enumerate()
            .map(|(n, target)| NewLink {
                key: format!("l{n}"),
                target,
            })
            .collect();
        self.work
            .entry_with_links(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: key.to_owned(),
                    author: agent(),
                    body: format!("{key} links{text}"),
                    to: Vec::new(),
                },
                on,
                Vec::new(),
                EntryMeta::default(),
                ItemLinks {
                    links,
                    names: self.settings.board_names().await.expect("names"),
                },
            )
            .await
            .expect("linked")
            .0
            .id
    }

    async fn reparent(&self, child: &NodeId, parent: Option<&NodeId>) {
        let now = self.work.node(child).await.expect("child");
        self.work
            .reparent_card(
                &now,
                parent,
                ChangeLine {
                    author: agent(),
                    body: "nested".to_owned(),
                    change: BoardChange::Pinned,
                    to: Vec::new(),
                },
            )
            .await
            .expect("nested");
    }

    async fn moved(&self, card: &NodeId, column: &str) {
        let now = self.work.node(card).await.expect("card");
        self.work
            .move_card(&now, agent(), column, &self.columns)
            .await
            .expect("moved");
    }
}

/// Cards in the private column and out of it, nested under private and public
/// parents, moved each way, archived, deleted, a run's steps on each side, and a
/// card never made; a comment, question, answer and outcome on each; a file on
/// every card and entry; and comments linking cards and entries on both sides.
async fn board() -> Board {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
    let work = WorkGraph::open_at(&root.join("work.db"), &cascade())
        .await
        .expect("work.db");
    let settings = SettingsDb::open(root.join("settings.db"))
        .await
        .expect("settings.db");
    settings
        .board_column_add(PRIVATE, Some("Ideas"))
        .await
        .expect("add");
    settings
        .board_column_set_private(PRIVATE, true)
        .await
        .expect("private");
    let columns = board_columns(&settings)
        .await
        .expect("columns")
        .declared()
        .expect("declared");
    let mut b = Board {
        _dir: dir,
        _files: tempfile::tempdir().expect("tempdir"),
        work,
        settings,
        columns,
        cards: Vec::new(),
        entries: Vec::new(),
        files: Vec::new(),
        standing: Vec::new(),
    };
    let open = b.card("open", "backlog").await.id;
    let secret = b.card("secret", PRIVATE).await.id;
    let child = b.card("child", "backlog").await.id;
    b.reparent(&child, Some(&secret)).await;
    let grandchild = b.card("grandchild", "ready").await.id;
    b.reparent(&grandchild, Some(&child)).await;
    // Under the private card, then under the open one: its thread names both.
    let rehomed = b.card("rehomed", "backlog").await.id;
    b.reparent(&rehomed, Some(&secret)).await;
    b.reparent(&rehomed, Some(&open)).await;
    let hidden_child = b.card("hidden-child", PRIVATE).await.id;
    b.reparent(&hidden_child, Some(&open)).await;
    let moved_in = b.card("moved-in", "backlog").await.id;
    let moved_out = b.card("moved-out", PRIVATE).await.id;
    let archived_secret = b.card("archived-secret", PRIVATE).await;
    let archived_open = b.card("archived-open", "backlog").await;
    let doomed = b.card("doomed", "backlog").await;
    let doomed_secret = b.card("doomed-secret", PRIVATE).await;
    let step_secret = b.step("step-secret", PRIVATE).await.id;
    let step_open = b.step("step-open", "backlog").await.id;
    let gone = b.work.id_for(WorkNodeKind::Card, "never-made").expect("id");
    let made = [
        open.clone(),
        secret.clone(),
        child.clone(),
        grandchild.clone(),
        rehomed.clone(),
        hidden_child.clone(),
        moved_in.clone(),
        moved_out.clone(),
        archived_secret.id.clone(),
        archived_open.id.clone(),
        doomed.id.clone(),
        doomed_secret.id.clone(),
        step_secret.clone(),
        step_open.clone(),
    ];
    let mut entries = Vec::new();
    for (n, on) in made.iter().enumerate() {
        let said = b
            .entry(
                &format!("c{n}"),
                WorkNodeKind::Comment,
                WorkEdgeKind::On,
                on,
            )
            .await;
        let asked = b
            .entry(
                &format!("q{n}"),
                WorkNodeKind::Question,
                WorkEdgeKind::On,
                on,
            )
            .await;
        let answered = b
            .entry(
                &format!("a{n}"),
                WorkNodeKind::Answer,
                WorkEdgeKind::Answers,
                &asked,
            )
            .await;
        let outcome = b
            .entry(
                &format!("o{n}"),
                WorkNodeKind::Outcome,
                WorkEdgeKind::On,
                on,
            )
            .await;
        entries.extend([said, asked, answered, outcome]);
    }
    // Links written while every target stands where it was made, so the moves
    // below turn a public target private and a private one public. A card a link
    // names cannot be deleted, so none names the doomed cards or their entries.
    let doomed_ids = [doomed.id.clone(), doomed_secret.id.clone()];
    let mut linked_from = Vec::new();
    for (n, on) in [&open, &secret, &child, &moved_in, &step_open]
        .into_iter()
        .enumerate()
    {
        let mut targets: Vec<NewLinkTarget> = made
            .iter()
            .filter(|card| *card != on && !doomed_ids.contains(card))
            .map(|card| NewLinkTarget::Card(card.clone()))
            .collect();
        targets.extend(
            entries
                .iter()
                .enumerate()
                .filter(|(at, _)| !doomed_ids.contains(&made[at / 4]))
                .map(|(_, id)| NewLinkTarget::Comment(id.clone())),
        );
        linked_from.push(b.linking(&format!("links-{n}"), on, targets).await);
    }
    entries.extend(linked_from);
    b.moved(&moved_in, PRIVATE).await;
    b.moved(&moved_out, "backlog").await;
    b.work
        .archive_card(&archived_secret, agent())
        .await
        .expect("archived");
    b.work
        .archive_card(&archived_open, agent())
        .await
        .expect("archived");

    let file = b._files.path().join("notes.md");
    std::fs::write(&file, b"line 1\n").expect("a file");
    let policy = AttachPolicy::new(std::num::NonZeroU64::new(1024).expect("non-zero"));
    let mut files = Vec::new();
    for on in made.iter().chain(&entries) {
        let probed = AttachmentFile::probe(&file, None, &policy).expect("probe");
        files.push(
            b.work
                .attach(on, agent(), probed)
                .await
                .expect("attached")
                .id,
        );
    }
    for doomed in [&doomed, &doomed_secret] {
        let now = b.work.node(&doomed.id).await.expect("doomed");
        b.work.delete_card(&now).await.expect("deleted");
    }
    b.standing = made
        .iter()
        .filter(|id| **id != doomed.id && **id != doomed_secret.id)
        .cloned()
        .collect();
    b.cards = made.to_vec();
    b.cards.push(gone);
    b.entries = entries;
    b.files = files;
    b
}

fn readers(board: &hylla_work::BoardColumns) -> Vec<Sight> {
    vec![
        Sight::of(Reader::Person, board),
        Sight::person(),
        Sight::of(Reader::Agent, board),
        Sight::new(Reader::Agent, BTreeSet::from([PRIVATE.to_owned()])),
        Sight::new(Reader::Agent, BTreeSet::new()),
    ]
}

fn every_id(b: &Board) -> Vec<NodeId> {
    b.cards
        .iter()
        .chain(&b.entries)
        .chain(&b.files)
        .cloned()
        .collect()
}

fn as_every_kind(id: &NodeId) -> [Subject<'_>; 3] {
    [
        Subject::Card(id),
        Subject::Entry(id),
        Subject::Attachment(id),
    ]
}

/// The subject a caller names for `id` by its kind, as the queue, a link and a
/// receipt each do.
fn true_subject(id: &NodeId) -> Subject<'_> {
    match WorkNodeKind::of_id(id) {
        Some(WorkNodeKind::Card) => Subject::Card(id),
        Some(WorkNodeKind::Attachment) => Subject::Attachment(id),
        _ => Subject::Entry(id),
    }
}

/// An id asked as a card, an entry or a file is judged as what it names: never
/// seen where its own kind is not, on the whole board, by any reader.
#[tokio::test]
async fn an_id_is_judged_as_what_it_names_whatever_it_is_asked_as() {
    let b = board().await;
    let whole = b.work.head().await.expect("whole board");
    let all = board_columns(&b.settings).await.expect("columns");
    let mut asked = 0;
    for sight in readers(&all) {
        for id in every_id(&b) {
            let truly = sight
                .sees(&whole, None, true_subject(&id))
                .expect("true kind");
            for subject in as_every_kind(&id) {
                assert_eq!(
                    sight.sees(&whole, None, subject).expect("asked"),
                    truly,
                    "{:?} on {subject:?}",
                    sight.reader()
                );
                asked += 1;
            }
        }
    }
    assert_eq!(asked, 5 * 3 * every_id(&b).len());
    let agent = Sight::of(Reader::Agent, &all);
    assert!(
        !agent
            .sees(&whole, None, Subject::Entry(&b.files[1]))
            .expect("asked"),
        "a file on a private card, asked as an entry"
    );
}

/// The whole board holds no row for a card deleted or never made, nor for what
/// hung on one, so nothing says it was not private: an agent does not see it.
/// The person sees every place.
#[tokio::test]
async fn a_subject_with_no_row_is_never_seen_by_an_agent() {
    let b = board().await;
    let whole = b.work.head().await.expect("whole board");
    let all = board_columns(&b.settings).await.expect("columns");
    let mut absent = 0;
    for id in every_id(&b) {
        if whole.ids_contains(&id) {
            continue;
        }
        absent += 1;
        for sight in readers(&all) {
            assert_eq!(
                sight.sees(&whole, None, true_subject(&id)).expect("asked"),
                sight.reader() == Reader::Person,
                "{:?} on {id:?}",
                sight.reader()
            );
        }
    }
    // Two cards deleted, each with four entries and five files, and one never made.
    assert_eq!(absent, 2 * (1 + 4 + 5) + 1, "the absent rows");
}

/// Asks `subjects` on `view` and on `whole` for every reader: equal for those the
/// caller passes, and never seen on `view` where `whole` hides it for the rest.
fn compare(
    what: &str,
    view: &WorkHead,
    whole: &WorkHead,
    readers: &[Sight],
    passed: &BTreeSet<(u8, NodeId)>,
    every: &[NodeId],
) -> (usize, usize) {
    let (mut equal, mut bounded) = (0, 0);
    for sight in readers {
        for (kind, id) in passed {
            let subject = match kind {
                0 => Subject::Card(id),
                1 => Subject::Entry(id),
                _ => Subject::Attachment(id),
            };
            assert_eq!(
                sight.sees(view, None, subject).expect("narrow"),
                sight.sees(whole, None, subject).expect("whole"),
                "{what}: {:?} on {subject:?}, a subject its caller passes",
                sight.reader()
            );
            equal += 1;
        }
        for id in every {
            for subject in as_every_kind(id) {
                if sight.sees(view, None, subject).expect("narrow") {
                    assert!(
                        sight.sees(whole, None, subject).expect("whole"),
                        "{what}: {:?} on {subject:?} is seen narrow and hidden on the board",
                        sight.reader()
                    );
                }
                bounded += 1;
            }
        }
    }
    (equal, bounded)
}

fn passed_as(subject: Subject<'_>) -> Option<(u8, NodeId)> {
    match subject {
        Subject::Card(id) => Some((0, id.clone())),
        Subject::Entry(id) => Some((1, id.clone())),
        Subject::Attachment(id) => Some((2, id.clone())),
        Subject::Person | Subject::ProjectFile => None,
    }
}

/// The queue's view (`queue_view`, over `narrow_head`): the queue's blockers,
/// `hylla_assignment_set`'s named blockers and an assignment's own card each ask
/// a card as a card and a question as an entry, once the view holds its row.
#[tokio::test]
async fn the_queue_view_answers_as_the_whole_board() {
    let b = board().await;
    let at = b.work.high_water().await.expect("pin");
    let whole = b.work.head_at(at).await.expect("whole board");
    let all = board_columns(&b.settings).await.expect("columns");
    let readers = readers(&all);
    let every = every_id(&b);
    let passed_on = |view: &WorkHead, named: &[NodeId]| -> BTreeSet<(u8, NodeId)> {
        named
            .iter()
            .filter(|id| view.ids_contains(id))
            .filter_map(|id| match WorkNodeKind::of_id(id) {
                Some(WorkNodeKind::Card) => passed_as(Subject::Card(id)),
                Some(WorkNodeKind::Question) => passed_as(Subject::Entry(id)),
                _ => None,
            })
            .collect()
    };
    let (mut equal, mut bounded) = (0, 0);
    for id in &every {
        let named = std::slice::from_ref(id);
        let view = b.work.queue_view(named).await.expect("queue view");
        let (e, n) = compare(
            "queue view, one named",
            &view,
            &whole,
            &readers,
            &passed_on(&view, named),
            &every,
        );
        equal += e;
        bounded += n;
    }
    let view = b.work.queue_view(&every).await.expect("queue view");
    let passed = passed_on(&view, &every);
    // Every standing card and every question on one.
    assert_eq!(
        passed.len(),
        2 * b.standing.len(),
        "the subjects the queue passes"
    );
    let (e, n) = compare(
        "queue view, all named",
        &view,
        &whole,
        &readers,
        &passed,
        &every,
    );
    equal += e;
    bounded += n;
    assert!(equal > 0 && bounded > 0, "compared {equal} and {bounded}");
}

/// The subjects `hylla_card_get`, `hylla_board_entry_get` and a named
/// `hylla_board_get` ask on a card's thread view: each link target on the card
/// and its entries, each card a board-change line names, and the card's parent.
fn thread_subjects(whole: &WorkHead, card: &NodeId) -> BTreeSet<(u8, NodeId)> {
    let mut rendered = vec![card.clone()];
    for entry in whole.sources_into(card, WorkEdgeKind::On) {
        rendered.extend(whole.sources_into(&entry, WorkEdgeKind::Answers));
        rendered.push(entry);
    }
    let mut passed = BTreeSet::new();
    for id in &rendered {
        let node = whole.node(id).expect("rendered row");
        for link in &node.links {
            let subject = match &link.target {
                LinkTarget::Card { id } => Subject::Card(id),
                LinkTarget::Comment { id, .. } => Subject::Entry(id),
                LinkTarget::File { attachment, .. } => Subject::Attachment(attachment),
                LinkTarget::Person { .. } => Subject::Person,
            };
            passed.extend(passed_as(subject));
        }
        node.words(|named| {
            passed.insert((0, named.clone()));
            Ok::<_, std::convert::Infallible>(String::new())
        })
        .expect("words");
        if let Some(BoardChange::Reparented { from, to }) = &node.change {
            passed.extend(from.iter().chain(to).map(|id| (0, id.clone())));
        }
    }
    for edge in whole.edges_from(card).expect("edges") {
        if edge.kind == WorkEdgeKind::ChildOf {
            passed.insert((0, edge.to));
        }
    }
    passed
}

/// A card's thread view (`card_thread_head_at`, over the support view) answers
/// every subject its readers ask as the whole board does, and is never looser.
#[tokio::test]
async fn a_cards_thread_view_answers_as_the_whole_board() {
    let b = board().await;
    let at = b.work.high_water().await.expect("pin");
    let whole = b.work.head_at(at).await.expect("whole board");
    let all = board_columns(&b.settings).await.expect("columns");
    let readers = readers(&all);
    let every = every_id(&b);
    let mut asked = 0;
    for card in &b.standing {
        let view = b
            .work
            .card_thread_head_at(card, at)
            .await
            .expect("thread view");
        let passed = thread_subjects(&whole, card);
        asked += passed.len();
        compare("thread view", &view, &whole, &readers, &passed, &every);
    }
    // Five cards each link 13 cards and 11 entries, and lines name the parents.
    assert!(asked > 5 * 24, "subjects the thread readers pass: {asked}");
}
