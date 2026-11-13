//! A card's history on the person's board: each line the board writes for a
//! move, pin, archive or restore is the card's history, never its thread.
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
use crate::board_control::kanban_card_pin;
use crate::dto::{CardPinRequest, KanbanEntry, KanbanFreeCard};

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

/// A card in `ready` carrying one remark by `builder`; returns its id.
async fn remarked_card(work: &WorkGraph) -> String {
    let card = work
        .create_card(
            NewCard {
                key: "worked".to_owned(),
                author: Author::new("orch").expect("author"),
                title: "Worked card".to_owned(),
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
            key: "said".to_owned(),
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
