//! What a whole-word keyword search, and a search with no query, read from
//! `work.db` as the board grows with cards they do not return. Each reads
//! every card's compact facts, one row a card, and beyond that only the
//! threads of the cards it matches or shows, so the rows and edges its reader
//! maps stay the same however many other cards the board holds. Real SQLite
//! `work.db`; the counts are the file reader's own.

use std::num::NonZeroUsize;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_work::{
    AttachPolicy, AttachmentFile, Author, BoardQuery, BoardSearch, BoardSearchPage,
    DeclaredColumns, NewCard, NewQuestion, NewWorkNode, WorkEdgeKind, WorkGraph, WorkLimits,
    WorkNode, WorkNodeKind,
};

/// Only on the cards the search is for.
const WORD: &str = "zyxheronword";

/// Cards the search is for, each with a thread.
const MATCHED: usize = 3;

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

fn columns() -> DeclaredColumns {
    DeclaredColumns::new(["backlog", "running", "done"]).expect("declared columns")
}

fn orch() -> Author {
    Author::new("orchestrator").expect("author")
}

async fn card(work: &WorkGraph, key: &str, title: &str) -> WorkNode {
    work.create_card(
        NewCard {
            key: key.to_owned(),
            author: orch(),
            title: title.to_owned(),
            column: "backlog".to_owned(),
            body: "the body".to_owned(),
            to: Vec::new(),
        },
        &columns(),
    )
    .await
    .expect("card")
}

/// A comment with a file on it, and an answered question, on `on`.
async fn thread(work: &WorkGraph, files: &tempfile::TempDir, on: &WorkNode, key: &str) {
    let said = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: format!("{key}-c"),
                author: orch(),
                body: "a remark".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, on.id.clone())],
        )
        .await
        .expect("comment");
    let path = files.path().join(format!("{key}-notes.txt"));
    std::fs::write(&path, b"notes").expect("file");
    let policy = AttachPolicy::new(std::num::NonZeroU64::new(1024).expect("non-zero"));
    let file = AttachmentFile::probe(&path, Some("text/plain"), &policy).expect("probe");
    work.attach(&said.id, orch(), file).await.expect("attach");
    let asked = work
        .ask(
            &on.id,
            NewQuestion {
                key: format!("{key}-q"),
                author: orch(),
                title: "A question".to_owned(),
                body: "which way".to_owned(),
                refs: Vec::new(),
                to: Vec::new(),
                terminal: None,
            },
            &WorkLimits::resolve(&cascade()).expect("limits"),
            &[],
        )
        .await
        .expect("question");
    work.answer(&asked, orch(), "this way")
        .await
        .expect("answer");
}

/// A board of [`MATCHED`] cards holding [`WORD`] and `others` cards that do
/// not, every card with the same thread.
async fn board(dir: &tempfile::TempDir, files: &tempfile::TempDir, others: usize) -> WorkGraph {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    let work = WorkGraph::open_at(&path, &cascade())
        .await
        .expect("open work graph");
    for i in 0..MATCHED {
        let key = format!("m{i}");
        let on = card(&work, &key, &format!("the {WORD} plan")).await;
        thread(&work, files, &on, &key).await;
    }
    for i in 0..others {
        let key = format!("u{i:03}");
        let on = card(&work, &key, "another plan").await;
        thread(&work, files, &on, &key).await;
    }
    work
}

/// Rows and edges the file's reader mapped while `req` ran, and its page.
async fn cost(work: &WorkGraph, req: &BoardSearch) -> ((u64, u64), BoardSearchPage) {
    let rows = || {
        (
            work.reader_payload_row_count()
                .expect("the file's row counter"),
            work.reader_edge_row_count()
                .expect("the file's edge counter"),
        )
    };
    let before = rows();
    let page = work.search_board(req, None).await.expect("search");
    let after = rows();
    ((after.0 - before.0, after.1 - before.1), page)
}

fn keyword(text: &str) -> BoardSearch {
    BoardSearch {
        query: Some(BoardQuery::Keyword(text.to_owned())),
        ..BoardSearch::default()
    }
}

/// Red while every search reads the whole board: each card added adds its
/// card, comment, file, question and answer rows, and their edges, to every
/// search. The control is the same word still being typed, which is matched
/// against every word on the board and so must read the whole board.
#[tokio::test]
async fn a_whole_word_search_reads_the_same_rows_however_many_other_cards_there_are() {
    let whole_word = keyword(&format!("{WORD} "));
    let typing = keyword(WORD);
    let first_card = BoardSearch {
        limit: NonZeroUsize::new(1),
        ..BoardSearch::default()
    };
    let mut seen = Vec::new();
    for others in [0, 16, 64] {
        let dir = tempfile::tempdir().expect("tempdir");
        let files = tempfile::tempdir().expect("files");
        let work = board(&dir, &files, others).await;

        let (word_rows, word) = cost(&work, &whole_word).await;
        assert_eq!(word.matched, MATCHED, "{others}: {word:?}");
        assert_eq!(word.report.on_board, MATCHED + others);
        let (typing_rows, typed) = cost(&work, &typing).await;
        assert_eq!(typed.matched, MATCHED, "{others}: {typed:?}");
        let (first_rows, first) = cost(&work, &first_card).await;
        assert_eq!(first.cards.len(), 1, "{others}: {first:?}");
        assert_eq!(first.matched, MATCHED + others);
        eprintln!(
            "others={others} whole_word={word_rows:?} typing={typing_rows:?} \
             first_card={first_rows:?} reported={}",
            word.report.board_rows_read
        );
        seen.push((
            others,
            word_rows,
            typing_rows,
            first_rows,
            // Facts are one row a card; what is left is the threads read.
            word.report.board_rows_read - word.report.on_board,
        ));
    }

    let (_, word0, typing0, first0, reported0) = seen[0];
    for &(others, word, typing, first, reported) in &seen[1..] {
        assert_eq!(
            word, word0,
            "a whole word read more with {others} other cards: {seen:?}"
        );
        assert_eq!(
            first, first0,
            "the first card read more with {others} other cards: {seen:?}"
        );
        assert_eq!(
            reported, reported0,
            "the reported cost beyond the facts grew with {others} other cards: {seen:?}"
        );
        // Control: the whole board read grows with the board, so the counters
        // can see what the compact read does not pay.
        assert!(
            typing.0 > typing0.0 && typing.1 > typing0.1,
            "the control must grow with {others} other cards: {seen:?}"
        );
    }
}
