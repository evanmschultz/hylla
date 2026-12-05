//! The entries found across the board on the cards a caller offers, on both
//! board-file formats: true hits only, best first, each with its card, and no
//! row read for a hit on a card not offered. Real SQLite `work.db` files.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat, prepare_board_file};
use hylla_work::{
    Author, DeclaredColumns, EntryAsk, EntryPageError, EntryWords, NewCard, NewWorkNode,
    WorkEdgeKind, WorkGraph, WorkNode, WorkNodeKind,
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
        let offered = &std::sync::Arc::new(std::collections::HashSet::from([shown.id.clone()]));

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
            BoardFormat::Lean => unreachable!("no board suite runs over Lean"),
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

/// A page says more follow only when a hit on an offered card follows it. The
/// one hit a page asks beyond its own may be the last the index holds for the
/// cards offered: the walk then fills on it, and the page still says one
/// follows. A page that ends on that last hit says none follow, though hits on
/// a card not offered are in the index too.
#[tokio::test]
async fn a_page_says_more_follow_only_when_a_hit_follows_it() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let work = open_as(&dir, format).await;
        let shown = card(&work, "shown").await;
        let hidden = card(&work, "hidden").await;
        for n in 0..3 {
            comment(&work, &format!("s{n}"), "writer", &shown, "ocelot here").await;
        }
        for n in 0..2 {
            comment(&work, &format!("h{n}"), "writer", &hidden, "ocelot here").await;
        }
        let at = work.high_water().await.expect("pin");
        let offered = &std::sync::Arc::new(std::collections::HashSet::from([shown.id.clone()]));
        let asked = &EntryAsk::of("ocelot").expect("a word long enough");

        let first = work
            .entry_page(asked, at, offered, None, 2)
            .await
            .expect("first page");
        assert_eq!(first.shown.len(), 2, "{format:?}");
        assert_eq!(
            first.next_after(2),
            Some(2),
            "{format:?}: the third hit follows"
        );

        let last = work
            .entry_page(asked, at, offered, Some(2), 2)
            .await
            .expect("last page");
        assert_eq!(last.shown.len(), 1, "{format:?}");
        assert_eq!(last.next_after(1), None, "{format:?}: none follow the last");

        let whole = work
            .entry_page(asked, at, offered, None, 3)
            .await
            .expect("a page of every hit");
        assert_eq!(whole.shown.len(), 3, "{format:?}");
        assert_eq!(
            whole.next_after(3),
            None,
            "{format:?}: a full page that ends on the last hit"
        );
        assert!(
            whole.shown.iter().all(|entry| entry.card == shown.id),
            "{format:?}: only the offered card's"
        );

        let past = work.entry_page(asked, at, offered, Some(3), 2).await;
        assert!(
            matches!(
                past,
                Err(EntryPageError::PastTheEnd {
                    cursor: 3,
                    total: 3
                })
            ),
            "{format:?}: {past:?}"
        );
    }
}

/// A word that begins a later line is found, after a line break, a tab, and a
/// carriage return with a line feed; a text that holds the word only with an
/// `n` or a `t` in front of it is not.
#[tokio::test]
async fn a_word_at_the_start_of_a_later_line_is_found() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let work = open_as(&dir, format).await;
        let on = card(&work, "on").await;
        let mut wanted = vec![
            comment(&work, "lf", "writer", &on, "Done.\nPlan ready")
                .await
                .id,
            comment(&work, "tab", "writer", &on, "Done.\n\tplan indented")
                .await
                .id,
            comment(&work, "crlf", "writer", &on, "Done.\r\nplan with crlf")
                .await
                .id,
        ];
        comment(&work, "n", "writer", &on, "the nplan word").await;
        comment(&work, "t", "writer", &on, "the tplan word").await;
        let at = work.high_water().await.expect("pin");
        let offered = &std::sync::Arc::new(std::collections::HashSet::from([on.id.clone()]));
        wanted.sort();
        for typed in ["plan", "plan ", "pla"] {
            let found = work
                .entries_found(&EntryWords::of(typed), at, offered, 50)
                .await
                .expect("found");
            let mut ids: Vec<_> = found.hits.iter().map(|(id, _)| id.clone()).collect();
            ids.sort();
            assert_eq!(ids, wanted, "{format:?}: {typed:?}");
        }
        let both = work
            .entries_found(&EntryWords::of("ready plan"), at, offered, 50)
            .await
            .expect("found");
        assert_eq!(both.hits.len(), 1, "{format:?}: every word");
    }
}
