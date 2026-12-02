//! Every card edit asks who made the card, and that question reads the card's
//! history. On a big board that read must cost the edited card's own versions,
//! never every version of every card. Real SQLite for both files, through the
//! public surface only, rows counted by the real adapter's reader.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_settings::SettingsDb;
use hylla_work::{Author, Board, NewCard, WorkGraph, WorkLimits, WorkNode, board_columns};

/// Versions each other card carries: its creation and this many edits after.
const OTHER_EDITS: usize = 3;
/// Versions the measured card carries: its creation and this many edits after.
const OWN_EDITS: usize = 2;

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

struct World {
    _dir: tempfile::TempDir,
    work: WorkGraph,
    settings: SettingsDb,
    limits: WorkLimits,
}

async fn world() -> World {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
    let cascade = cascade();
    let work = WorkGraph::open_at(&root.join("work.db"), &cascade)
        .await
        .expect("work.db");
    let settings = SettingsDb::open(root.join("settings.db"))
        .await
        .expect("settings.db");
    let limits = WorkLimits::resolve(&cascade).expect("limits");
    World {
        _dir: dir,
        work,
        settings,
        limits,
    }
}

fn agent() -> Author {
    Author::new("orchestrator").expect("author")
}

impl World {
    fn rows(&self) -> u64 {
        self.work
            .reader_payload_row_count()
            .expect("real adapter observer")
    }

    async fn card(&self, key: &str) -> WorkNode {
        let columns = board_columns(&self.settings)
            .await
            .expect("columns")
            .declared()
            .expect("declared");
        self.work
            .create_card(
                NewCard {
                    key: key.to_owned(),
                    author: agent(),
                    title: format!("Card {key}"),
                    column: "ready".to_owned(),
                    body: format!("text of {key}"),
                    to: Vec::new(),
                },
                &columns,
            )
            .await
            .expect("card")
    }

    /// Writes `edits` new texts on `card` through the board, each a version.
    async fn edit(&self, card: &WorkNode, edits: usize) -> WorkNode {
        let board = Board::new(&self.work, &self.settings);
        let mut now = self.work.node(&card.id).await.expect("read");
        for _ in 0..edits {
            // Each text differs from the last, so every edit writes a version.
            let text = format!("{}, edited", now.body);
            now = board
                .edit(&now, &agent(), None, Some(text), &self.limits)
                .await
                .expect("edit");
        }
        now
    }
}

/// Rows read by `history` of one card with `OWN_EDITS + 1` versions, beside
/// `others` cards that each hold `OTHER_EDITS + 1` versions.
/// Other cards' versions are written between the measured card's own, so the
/// history must pick its card's versions out of an interleaved store.
async fn history_rows(others: usize) -> u64 {
    let w = world().await;
    let own = w.card("own").await;
    for index in 0..others {
        let other = w.card(&format!("other-{index}")).await;
        w.edit(&other, OTHER_EDITS).await;
        if index == others / 2 {
            w.edit(&own, 1).await;
        }
    }
    w.edit(&own, OWN_EDITS - usize::from(others > 0)).await;
    let before = w.rows();
    let history = w.work.history(&own.id).await.expect("history");
    let read = w.rows() - before;

    assert_eq!(history.len(), OWN_EDITS + 1, "{history:?}");
    assert!(
        history.iter().all(|v| v.node.id == own.id),
        "only the card's own versions: {history:?}"
    );
    assert_eq!(history[0].node.body, "text of own", "oldest first");
    assert!(
        history
            .windows(2)
            .all(|pair| pair[0].window.snapshot_start < pair[1].window.snapshot_start),
        "oldest first: {history:?}"
    );
    let (head, closed) = history.split_last().expect("versions");
    assert_eq!(head.window.snapshot_end, None, "the last version is HEAD");
    assert!(
        closed.iter().all(|v| v.window.snapshot_end.is_some()),
        "every earlier version is closed and still listed: {history:?}"
    );
    assert_eq!(
        w.work.node(&own.id).await.expect("read").body,
        head.node.body,
        "the last version is what the card reads now"
    );
    read
}

/// Rows read by one edit of a card with `OWN_EDITS + 1` versions, beside
/// `others` cards that each hold `OTHER_EDITS + 1` versions.
async fn edit_rows(others: usize) -> u64 {
    let w = world().await;
    for index in 0..others {
        let other = w.card(&format!("other-{index}")).await;
        w.edit(&other, OTHER_EDITS).await;
    }
    let own = w.card("own").await;
    let own = w.edit(&own, OWN_EDITS).await;
    let before = w.rows();
    w.edit(&own, 1).await;
    w.rows() - before
}

/// One card edit, which asks who made the card, reads the same rows beside
/// 0, 16 or 64 other cards that were each edited.
#[tokio::test]
async fn one_card_edit_reads_no_version_of_another_card() {
    let mut measured = Vec::new();
    for others in [0, 16, 64] {
        measured.push((others, edit_rows(others).await));
    }
    let (_, alone) = measured[0];
    for &(others, read) in &measured {
        assert_eq!(
            read, alone,
            "beside {others} other cards one edit read {read} rows; \
             beside none it read {alone}: {measured:?}"
        );
    }
}

/// The history of one card reads its own versions and the card itself, the
/// same rows beside 0, 16 or 64 other cards that were each edited.
#[tokio::test]
async fn a_cards_history_reads_only_its_own_versions_on_a_big_board() {
    let mut measured = Vec::new();
    for others in [0, 16, 64] {
        measured.push((others, history_rows(others).await));
    }
    // One row to learn the card's kind, then one per version of its own.
    let own = u64::try_from(OWN_EDITS + 2).expect("small");
    let (_, alone) = measured[0];
    for &(others, read) in &measured {
        assert!(
            read <= own && read == alone,
            "beside {others} other cards one card's history read {read} rows; \
             it holds {} versions, and beside none it read {alone}: {measured:?}",
            OWN_EDITS + 1
        );
    }
}
