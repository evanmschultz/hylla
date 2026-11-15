//! The entries found across the board on the cards a caller offers, on both
//! board-file formats: true hits only, best first, each with its card, and no
//! row read for a hit on a card not offered. Real SQLite `work.db` files.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat, prepare_board_file};
use hylla_work::{
    Author, DeclaredColumns, EntryWords, NewCard, NewWorkNode, WorkEdgeKind, WorkGraph, WorkNode,
    WorkNodeKind,
};

async fn open_as(dir: &tempfile::TempDir, format: BoardFormat) -> WorkGraph {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    prepare_board_file(path.as_std_path(), format).expect("board file");
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    let work = WorkGraph::open_at(&path, &cascade).await.expect("open");
    assert_eq!(work.format(), format);
    work
}

async fn card(work: &WorkGraph, key: &str) -> WorkNode {
    work.create_card(
        NewCard {
            key: key.to_owned(),
            author: Author::new("orchestrator").expect("author"),
            title: format!("Card {key}"),
            column: "backlog".to_owned(),
            body: String::new(),
            to: Vec::new(),
        },
        &DeclaredColumns::new(["backlog"]).expect("columns"),
    )
    .await
    .expect("card")
}

async fn comment(work: &WorkGraph, key: &str, author: &str, on: &WorkNode, body: &str) -> WorkNode {
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Comment,
            key: key.to_owned(),
            author: Author::new(author).expect("author"),
            body: body.to_owned(),
            to: Vec::new(),
        },
        &[(WorkEdgeKind::On, on.id.clone())],
    )
    .await
    .expect("comment")
}

#[tokio::test]
async fn only_true_hits_on_offered_cards_are_found_and_read() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let work = open_as(&dir, format).await;
        let shown = card(&work, "shown").await;
        let hidden = card(&work, "hidden").await;
        let short = comment(&work, "s1", "writer", &shown, "ocelot").await;
        let long = comment(&work, "s2", "writer", &shown, "ocelot and more words").await;
        for n in 0..3 {
            comment(&work, &format!("h{n}"), "writer", &hidden, "ocelot here").await;
        }
        comment(&work, "m", "zebrawriter", &shown, "plain words").await;
        let at = work.high_water().await.expect("pin");
        let offered = |c: &hylla_model::NodeId| *c == shown.id;

        let found = work
            .entries_found(&EntryWords::of("ocelot"), at, offered, 50)
            .await
            .expect("found");
        assert_eq!(
            found.hits,
            [
                (short.id.clone(), shown.id.clone()),
                (long.id.clone(), shown.id.clone())
            ],
            "{format:?}: best first, the hidden card's dropped"
        );
        assert!(
            found
                .rows
                .keys()
                .all(|id| *id == short.id || *id == long.id),
            "{format:?}: no row read for a hit on a card not offered: {:?}",
            found.rows.keys().collect::<Vec<_>>()
        );
        match format {
            // The Compact index holds the text alone: no row is read to check it.
            BoardFormat::Compact => assert!(found.rows.is_empty(), "{format:?}"),
            BoardFormat::Legacy => assert_eq!(found.rows.len(), 2, "{format:?}"),
        }

        let by_writer = work
            .entries_found(&EntryWords::of("zebrawriter"), at, offered, 50)
            .await
            .expect("found");
        assert!(
            by_writer.hits.is_empty(),
            "{format:?}: a writer's name is no entry's text: {:?}",
            by_writer.hits
        );
    }
}
