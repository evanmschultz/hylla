//! A card's history on the person's board: each line the board writes for a
//! move, pin, archive, restore, edit, re-parent, recipients, editors or
//! style change is the card's history, never its thread.
//! Every read the person has (one card, the board, and the node-by-node
//! oracle) holds that over both stored board shapes.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_settings::SettingsDb;
use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat, prepare_board_file};
use hylla_work::{
    Author, DeclaredColumns, NewCard, NewWorkNode, WorkEdgeKind, WorkGraph, WorkNodeKind,
};
use pretty_assertions::assert_eq;

use super::{
    CardDeleteError, kanban_board, kanban_card, kanban_card_archive, kanban_card_delete,
    kanban_card_move, legacy,
};
use crate::board_control::{
    kanban_card_edit, kanban_card_pin, kanban_card_reparent, kanban_card_style,
};
use crate::dto::{
    CardEditRequest, CardPinRequest, CardReparentRequest, CardStyleRequest, KanbanEntry,
    KanbanFreeCard, LinkRequest, LinkRequestTarget,
};

const COLUMNS: [&str; 2] = ["ready", "running"];

fn person() -> Author {
    Author::new("evan").expect("author")
}

fn builder() -> Author {
    Author::new("builder").expect("author")
}

/// A board file in `format` and settings declaring [`COLUMNS`].
async fn board(dir: &tempfile::TempDir, format: BoardFormat) -> (WorkGraph, SettingsDb) {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
    prepare_board_file(path.as_std_path(), format).expect("board file");
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
    let work = WorkGraph::open_at(&path, &cascade).await.expect("open");
    assert_eq!(work.format(), format);
    let settings = SettingsDb::open_in_memory().await.expect("settings");
    for (at, column) in (1000..).step_by(10).zip(COLUMNS) {
        settings
            .vocab_column_declare(column, at)
            .await
            .expect("column");
    }
    (work, settings)
}

fn orch() -> Author {
    Author::new("orch").expect("author")
}

/// A card in `ready` carrying one remark by `builder`; returns its id.
async fn remarked_card(work: &WorkGraph) -> String {
    remarked_card_by(work, orch(), "worked", "Worked card").await
}

/// A card `maker` made in `ready` under `key`, carrying one remark by
/// `builder`; returns its id. Only a card's maker edits its words.
async fn remarked_card_by(work: &WorkGraph, maker: Author, key: &str, title: &str) -> String {
    let card = work
        .create_card(
            NewCard {
                key: key.to_owned(),
                author: maker,
                title: title.to_owned(),
                column: "ready".to_owned(),
                body: "its words".to_owned(),
                to: Vec::new(),
            },
            &DeclaredColumns::new(COLUMNS).expect("columns"),
        )
        .await
        .expect("card");
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Comment,
            key: format!("{key}-said"),
            author: builder(),
            body: "a real remark".to_owned(),
            to: Vec::new(),
        },
        &[(WorkEdgeKind::On, card.id.clone())],
    )
    .await
    .expect("remark");
    card.id.as_str().to_owned()
}

async fn version(work: &WorkGraph, card_id: &str) -> String {
    let id = crate::parse_node_id(card_id).expect("id");
    work.node(&id).await.expect("card").uuid.to_string()
}

/// Moves, pins, archives and restores the card as the person does.
async fn moved_pinned_archived_restored(work: &WorkGraph, settings: &SettingsDb, card_id: &str) {
    let at = version(work, card_id).await;
    kanban_card_move(work, settings, card_id, &at, "running", None, person())
        .await
        .expect("move");
    let at = version(work, card_id).await;
    kanban_card_pin(
        work,
        settings,
        &CardPinRequest {
            card_id: card_id.to_owned(),
            card_version: at,
            pinned: true,
        },
        person(),
    )
    .await
    .expect("pin");
    for archived in [true, false] {
        let at = version(work, card_id).await;
        kanban_card_archive(work, settings, card_id, &at, archived, person())
            .await
            .expect("archive or restore");
    }
}

fn kinds_and_bodies(entries: &[KanbanEntry]) -> Vec<(&str, &str)> {
    entries
        .iter()
        .map(|e| (e.kind.as_str(), e.body.as_str()))
        .collect()
}

fn actions(entries: &[KanbanEntry]) -> Vec<(&str, &str)> {
    entries
        .iter()
        .map(|e| {
            (
                e.kind.as_str(),
                e.change
                    .as_ref()
                    .and_then(|c| c["action"].as_str())
                    .unwrap_or_default(),
            )
        })
        .collect()
}

/// The card as each of the person's reads shows it: one card, the board and
/// the node-by-node oracle.
async fn every_read(work: &WorkGraph, settings: &SettingsDb, card_id: &str) -> [KanbanFreeCard; 3] {
    let one = kanban_card(work, card_id)
        .await
        .expect("card read")
        .free_card
        .expect("a free card");
    let find = |cards: Vec<KanbanFreeCard>| {
        cards
            .into_iter()
            .find(|c| c.id == card_id)
            .expect("the card on the board")
    };
    let board = find(
        kanban_board(work, settings, None)
            .await
            .expect("board")
            .free_cards,
    );
    let oracle = find(
        legacy::kanban_board(work, settings, None)
            .await
            .expect("oracle board")
            .free_cards,
    );
    [one, board, oracle]
}

/// A card moved, pinned, archived and restored keeps only its remark in its
/// thread; the four lines are its history, oldest first, on every read and
/// on both stored shapes.
#[tokio::test]
async fn the_lines_a_change_writes_are_the_cards_history_not_its_thread() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (work, settings) = board(&dir, format).await;
        let card_id = remarked_card(&work).await;
        moved_pinned_archived_restored(&work, &settings, &card_id).await;
        for (read, card) in ["card", "board", "oracle"]
            .into_iter()
            .zip(every_read(&work, &settings, &card_id).await)
        {
            assert_eq!(
                kinds_and_bodies(&card.comments),
                [("comment", "a real remark")],
                "{format} {read}: the thread holds no board line"
            );
            assert_eq!(
                actions(&card.history),
                [
                    ("board_change", "moved"),
                    ("board_change", "pinned"),
                    ("board_change", "archived"),
                    ("board_change", "restored"),
                ],
                "{format} {read}: every line is history, oldest first"
            );
            assert!(
                card.history.iter().all(|e| !e.body.is_empty()),
                "{format} {read}"
            );
        }
    }
}

/// A move by an agent adds nothing to the card's comments: no count rises,
/// and no new comment by someone else exists to wear an unread mark.
#[tokio::test]
async fn a_move_raises_no_comment_count_and_no_unread_mark() {
    let dir = tempfile::tempdir().expect("dir");
    let (work, settings) = board(&dir, BoardFormat::Legacy).await;
    let card_id = remarked_card(&work).await;
    let others = |card: &KanbanFreeCard| -> Vec<String> {
        card.comments
            .iter()
            .filter(|c| c.author != person().as_str())
            .map(|c| c.id.clone())
            .collect()
    };
    let before = every_read(&work, &settings, &card_id).await;
    let id = crate::parse_node_id(&card_id).expect("id");
    let card = work.node(&id).await.expect("card");
    hylla_work::Board::new(&work, &settings)
        .place(&card, &builder(), "running", None)
        .await
        .expect("an agent's move");
    let after = every_read(&work, &settings, &card_id).await;
    for (was, now) in before.iter().zip(&after) {
        assert_eq!(now.column, "running", "control: the move landed");
        assert_eq!(
            now.comments.len(),
            was.comments.len(),
            "no comment count rises"
        );
        assert_eq!(others(now), others(was), "nothing new to mark unread");
        assert_eq!(actions(&now.history), [("board_change", "moved")]);
    }
}

/// Someone who only moved a card, and never wrote in its thread, is still
/// one of its writers on every read: who may be addressed does not shrink
/// because the lines left the thread.
#[tokio::test]
async fn someone_who_only_changed_a_card_is_one_of_its_writers() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (work, settings) = board(&dir, format).await;
        let card_id = remarked_card(&work).await;
        for card in every_read(&work, &settings, &card_id).await {
            assert_eq!(card.writers, ["orch", "builder"], "{format}: control");
        }
        moved_pinned_archived_restored(&work, &settings, &card_id).await;
        for (read, card) in ["card", "board", "oracle"]
            .into_iter()
            .zip(every_read(&work, &settings, &card_id).await)
        {
            assert_eq!(
                card.writers,
                ["orch", "builder", "evan"],
                "{format} {read}: the mover counts"
            );
        }
    }
}

/// The thread a card is shown with holds no board line, so a delete of a
/// moved card given that thread goes; one given the lines too, as a reader
/// from before the lines left the thread sends, goes as well; and one that
/// misses a real comment is still refused.
#[tokio::test]
async fn a_delete_takes_a_moved_card_with_the_thread_it_was_shown() {
    for given_lines in [false, true] {
        let dir = tempfile::tempdir().expect("dir");
        let (work, settings) = board(&dir, BoardFormat::Legacy).await;
        let card_id = remarked_card(&work).await;
        moved_pinned_archived_restored(&work, &settings, &card_id).await;
        let [shown, ..] = every_read(&work, &settings, &card_id).await;
        let mut thread: Vec<String> = shown.comments.iter().map(|c| c.id.clone()).collect();
        if given_lines {
            thread.extend(shown.history.iter().map(|c| c.id.clone()));
        }
        let missing_remark: Vec<String> = shown.history.iter().map(|c| c.id.clone()).collect();
        let refused = kanban_card_delete(&work, &card_id, &shown.version, &missing_remark)
            .await
            .expect_err("a thread missing the remark is refused");
        assert!(
            matches!(refused, CardDeleteError::Drift { .. }),
            "lines {given_lines}: {refused:?}"
        );
        let deleted = kanban_card_delete(&work, &card_id, &shown.version, &thread)
            .await
            .unwrap_or_else(|e| panic!("lines {given_lines}: {e:?}"));
        assert_eq!(deleted.card_id, card_id);
        assert!(
            kanban_card(&work, &card_id)
                .await
                .expect("read")
                .free_card
                .is_none(),
            "lines {given_lines}: the card is gone"
        );
    }
}

/// On the wire `history` is optional both ways: a card with none sends no
/// such field, a reply from a host that never sent it parses, and a card
/// with history carries it.
#[tokio::test]
async fn history_is_optional_on_the_wire() {
    let dir = tempfile::tempdir().expect("dir");
    let (work, settings) = board(&dir, BoardFormat::Legacy).await;
    let card_id = remarked_card(&work).await;
    let [plain, ..] = every_read(&work, &settings, &card_id).await;
    let wire = serde_json::to_value(&plain).expect("json");
    assert!(wire.get("history").is_none(), "{wire}");
    let parsed: KanbanFreeCard = serde_json::from_value(wire).expect("a reply without history");
    assert_eq!(parsed, plain);

    moved_pinned_archived_restored(&work, &settings, &card_id).await;
    let [changed, ..] = every_read(&work, &settings, &card_id).await;
    let mut wire = serde_json::to_value(&changed).expect("json");
    assert_eq!(wire["history"].as_array().map(Vec::len), Some(4), "{wire}");
    let older = wire.as_object_mut().expect("an object").remove("history");
    assert!(older.is_some());
    let parsed: KanbanFreeCard = serde_json::from_value(wire).expect("an older host's reply");
    assert!(parsed.history.is_empty());
}

fn limits() -> hylla_work::WorkLimits {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).expect("limits"));
    hylla_work::WorkLimits::resolve(&cascade).expect("limits")
}

/// The person's edit of the card's title, text or links, as the app sends it.
async fn edit_as_the_person(
    work: &WorkGraph,
    settings: &SettingsDb,
    card_id: &str,
    title: Option<&str>,
    body: Option<&str>,
    links: Option<Vec<LinkRequest>>,
) {
    let request = CardEditRequest {
        card_id: card_id.to_owned(),
        card_version: version(work, card_id).await,
        title: title.map(str::to_owned),
        body: body.map(str::to_owned),
        links,
        to: None,
        editors: None,
    };
    kanban_card_edit(work, settings, &limits(), request, person())
        .await
        .expect("edit");
}

/// Each line's action, its words, and which of title and text it says
/// changed.
fn edit_lines(entries: &[KanbanEntry]) -> Vec<(&str, &str, bool, bool)> {
    entries
        .iter()
        .map(|e| {
            let change = e.change.as_ref().expect("a line records its change");
            (
                change["action"].as_str().unwrap_or_default(),
                e.body.as_str(),
                change["title"].as_bool().unwrap_or_default(),
                change["body"].as_bool().unwrap_or_default(),
            )
        })
        .collect()
}

/// Every edit that changes the card's title, its text, both, or its links
/// writes one line, and that line is the card's history, never its thread: the
/// remark stays the one comment, so no comment count rises. An edit giving
/// what the card already holds writes nothing. On every read and both stored
/// shapes.
#[tokio::test]
async fn each_edit_of_a_card_is_its_history_not_its_thread() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (work, settings) = board(&dir, format).await;
        let linked = remarked_card(&work).await;
        let card_id = remarked_card_by(&work, person(), "own", "Own card").await;
        let link = LinkRequest {
            key: "worked".to_owned(),
            target: LinkRequestTarget::Card { id: linked },
        };
        edit_as_the_person(&work, &settings, &card_id, Some("Mine"), None, None).await;
        edit_as_the_person(&work, &settings, &card_id, None, Some("new words"), None).await;
        edit_as_the_person(
            &work,
            &settings,
            &card_id,
            Some("Mine again"),
            Some("newer words"),
            None,
        )
        .await;
        edit_as_the_person(&work, &settings, &card_id, None, None, Some(vec![link])).await;
        // What the card already holds: no line.
        edit_as_the_person(&work, &settings, &card_id, Some("Mine again"), None, None).await;

        for (read, card) in ["card", "board", "oracle"]
            .into_iter()
            .zip(every_read(&work, &settings, &card_id).await)
        {
            assert_eq!(card.title, "Mine again", "{format} {read}: control");
            assert_eq!(card.links.len(), 1, "{format} {read}: control");
            assert_eq!(
                kinds_and_bodies(&card.comments),
                [("comment", "a real remark")],
                "{format} {read}: the thread holds no edit's line"
            );
            assert!(
                card.history.iter().all(|e| e.kind == "board_change"),
                "{format} {read}: {:?}",
                card.history
            );
            assert_eq!(
                edit_lines(&card.history),
                [
                    ("edited", "Renamed from “Own card” to “Mine”.", true, false),
                    ("edited", "Edited the text.", false, true),
                    (
                        "edited",
                        "Renamed from “Mine” to “Mine again” and edited the text.",
                        true,
                        true
                    ),
                    ("edited", "Edited the links.", false, false),
                ],
                "{format} {read}: each edit is one line of history, oldest first"
            );
        }
    }
}

/// A change to a card besides its words or its place.
#[derive(Debug, Clone, Copy)]
enum OtherChange {
    Reparent,
    Recipients,
    Editors,
    Style,
}

impl OtherChange {
    /// Makes the change as the app sends it: the person for each but the
    /// editors, whom only the card's maker names.
    async fn make(self, work: &WorkGraph, settings: &SettingsDb, card_id: &str, parent_id: &str) {
        let card_version = version(work, card_id).await;
        let card_id = card_id.to_owned();
        let edit = |to, editors| CardEditRequest {
            card_id: card_id.clone(),
            card_version: card_version.clone(),
            title: None,
            body: None,
            links: None,
            to,
            editors,
        };
        let made = match self {
            Self::Reparent => {
                let request = CardReparentRequest {
                    card_id: card_id.clone(),
                    card_version: card_version.clone(),
                    parent_id: Some(parent_id.to_owned()),
                };
                kanban_card_reparent(work, settings, request, person()).await
            }
            Self::Recipients => {
                let request = edit(Some(vec!["builder".to_owned()]), None);
                kanban_card_edit(work, settings, &limits(), request, person()).await
            }
            Self::Editors => {
                let request = edit(None, Some(vec!["builder".to_owned()]));
                kanban_card_edit(work, settings, &limits(), request, orch()).await
            }
            Self::Style => {
                let request = CardStyleRequest {
                    card_id: card_id.clone(),
                    card_version: card_version.clone(),
                    kind: None,
                    colour: Some("teal".to_owned()),
                };
                kanban_card_style(work, settings, request, person()).await
            }
        };
        made.unwrap_or_else(|e| panic!("{self:?}: {e:?}"));
    }
}

/// A re-parent, a recipients change, an editors change and a colour each
/// write one line, and each is the card's history, never its thread: the
/// remark stays the one comment after every one. On every read and both
/// stored shapes.
#[tokio::test]
async fn every_other_change_to_a_card_is_its_history_not_its_thread() {
    let table = [
        (OtherChange::Reparent, "reparented"),
        (OtherChange::Recipients, "recipients"),
        (OtherChange::Editors, "editors"),
        (OtherChange::Style, "styled"),
    ];
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (work, settings) = board(&dir, format).await;
        let parent = remarked_card_by(&work, orch(), "parent", "Parent card").await;
        let card_id = remarked_card(&work).await;
        let mut written = Vec::new();
        for (change, action) in table {
            change.make(&work, &settings, &card_id, &parent).await;
            written.push(("board_change", action));
            for (read, card) in ["card", "board", "oracle"]
                .into_iter()
                .zip(every_read(&work, &settings, &card_id).await)
            {
                assert_eq!(
                    kinds_and_bodies(&card.comments),
                    [("comment", "a real remark")],
                    "{format} {read} {change:?}: the thread holds no board line"
                );
                assert_eq!(
                    actions(&card.history),
                    written,
                    "{format} {read} {change:?}: one more line of history"
                );
                assert!(
                    card.history.iter().all(|e| !e.body.is_empty()),
                    "{format} {read} {change:?}: {:?}",
                    card.history
                );
            }
        }
        let [card, ..] = every_read(&work, &settings, &card_id).await;
        assert_eq!(
            (
                card.parent.as_deref(),
                card.to.as_slice(),
                card.colour.as_deref()
            ),
            (
                Some(parent.as_str()),
                ["builder".to_owned()].as_slice(),
                Some("teal")
            ),
            "{format}: control, every change landed"
        );
    }
}
