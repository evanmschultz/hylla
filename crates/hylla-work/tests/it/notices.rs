//! The bell's notices: kept in `work.db` until the person clears them or opens
//! what they point to, with no limit on how many. Real SQLite, through the
//! public surface only, reopened from the file to stand in for a relaunch.
//! Every behaviour test runs over both board formats; a Compact file keeps a
//! notice as a plain row, which the raw reads here look at directly.

use std::sync::Arc;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_storage::Storage;
use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat, prepare_board_file};
use hylla_work::{
    Author, DEVELOPER, NewNotice, NoticeKind, NoticeSource, ReadDevice, UserReadAction, WorkError,
    WorkGraph, WorkNodeKind, open_sqlite_at,
};
use uuid::Uuid;

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

/// A fresh board file in `format`, in its own folder.
struct Board {
    _dir: tempfile::TempDir,
    path: Utf8PathBuf,
}

fn board(format: BoardFormat) -> Board {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    prepare_board_file(path.as_std_path(), format).expect("board file");
    Board { _dir: dir, path }
}

async fn open(board: &Board) -> WorkGraph {
    WorkGraph::open_at(&board.path, &cascade())
        .await
        .expect("open work graph")
}

/// One number from the file, read with a plain connection.
fn count(board: &Board, sql: &str) -> i64 {
    rusqlite::Connection::open(board.path.as_std_path())
        .expect("raw")
        .query_row(sql, [], |row| row.get(0))
        .expect("count")
}

fn terminal(agent: &str, kind: NoticeKind) -> NewNotice {
    NewNotice {
        key: Uuid::new_v4(),
        source: NoticeSource::Terminal,
        agent: agent.to_owned(),
        kind,
        tab_id: 3,
        leaf_id: 7,
        session: Some(41),
        shell_pid: Some(9001),
        title: None,
        question_id: None,
        origin: Some("page-a".to_owned()),
        read: false,
    }
}

fn question(id: &str) -> NewNotice {
    NewNotice {
        source: NoticeSource::Terminal,
        tab_id: 0,
        leaf_id: 0,
        session: None,
        shell_pid: None,
        title: Some("Which lane?".to_owned()),
        question_id: Some(id.to_owned()),
        ..terminal("orchestrator", NoticeKind::Question)
    }
}

#[tokio::test]
async fn notices_are_still_there_after_a_reopen_newest_first_with_every_field() {
    for format in BOARD_FORMATS {
        let board = board(format);
        let first = terminal("claude", NoticeKind::Attention);
        let second = question("hylla.work@main/question/q1");
        let third = NewNotice {
            read: true,
            source: NoticeSource::Local,
            ..terminal("codex", NoticeKind::Finished)
        };
        {
            let work = open(&board).await;
            assert_eq!(work.format(), format);
            for n in [&first, &second, &third] {
                work.notice_add(n.clone()).await.expect("add");
            }
        }

        let work = open(&board).await;
        let kept = work.notices().await.expect("list");
        let keys: Vec<Uuid> = kept.iter().map(|n| n.key).collect();
        assert_eq!(
            keys,
            vec![third.key, second.key, first.key],
            "{format:?}: newest first"
        );

        let q = &kept[1];
        assert_eq!(q.record.kind, NoticeKind::Question);
        assert_eq!(q.record.agent, "orchestrator");
        assert_eq!(q.record.title.as_deref(), Some("Which lane?"));
        assert_eq!(
            q.record.question_id.as_deref(),
            Some("hylla.work@main/question/q1")
        );
        assert_eq!((q.record.session, q.record.shell_pid), (None, None));
        assert!(!q.record.read);
        let t = &kept[2];
        assert_eq!(t.record.source, NoticeSource::Terminal);
        assert_eq!(t.record.kind, NoticeKind::Attention);
        assert_eq!((t.record.tab_id, t.record.leaf_id), (3, 7));
        assert_eq!(
            (t.record.session, t.record.shell_pid),
            (Some(41), Some(9001))
        );
        assert_eq!(t.record.origin.as_deref(), Some("page-a"));
        assert_eq!(t.record.title, None);
        assert_eq!(kept[0].record.source, NoticeSource::Local);
        assert!(kept[0].record.read, "a notice written as read stays read");
        // Every row carries a uuid of its own version, beside the key.
        assert!(kept.iter().all(|n| !n.uuid.is_nil() && n.uuid != n.key));
        // Its node id is the same on both formats.
        assert_eq!(
            t.id,
            work.id_for(WorkNodeKind::Notice, &first.key.to_string())
                .expect("id")
        );
        assert!(
            time::OffsetDateTime::parse(
                &t.record.at,
                &time::format_description::well_known::Rfc3339
            )
            .is_ok()
        );
    }
}

/// The old in-app list dropped everything past fifty without a word. The
/// stored list keeps every notice until it is cleared.
#[tokio::test]
async fn no_notice_is_dropped_however_many_there_are() {
    for format in BOARD_FORMATS {
        let board = board(format);
        let work = open(&board).await;
        for _ in 0..120 {
            work.notice_add(terminal("claude", NoticeKind::Finished))
                .await
                .expect("add");
        }
        assert_eq!(
            open(&board).await.notices().await.expect("list").len(),
            120,
            "{format:?}"
        );
    }
}

#[tokio::test]
async fn a_cleared_notice_is_gone_for_good_and_the_rest_stay() {
    for format in BOARD_FORMATS {
        let board = board(format);
        let work = open(&board).await;
        let a = terminal("claude", NoticeKind::Attention);
        let b = terminal("codex", NoticeKind::Finished);
        let c = question("hylla.work@main/question/q2");
        for n in [&a, &b, &c] {
            work.notice_add(n.clone()).await.expect("add");
        }

        assert_eq!(work.notices_clear(&[b.key]).await.expect("clear"), 1);
        // Clearing it again, as a second device's tap a moment later would, is
        // no error and clears nothing.
        assert_eq!(work.notices_clear(&[b.key]).await.expect("again"), 0);
        // A key never written is the same: nothing to clear.
        assert_eq!(
            work.notices_clear(&[Uuid::new_v4()])
                .await
                .expect("unknown"),
            0
        );

        let left: Vec<Uuid> = open(&board)
            .await
            .notices()
            .await
            .expect("list")
            .iter()
            .map(|n| n.key)
            .collect();
        assert_eq!(left, vec![c.key, a.key], "{format:?}");

        // Clear all: every key the person was shown, in one write.
        assert_eq!(work.notices_clear(&[a.key, c.key]).await.expect("all"), 2);
        assert!(open(&board).await.notices().await.expect("list").is_empty());
        assert!(
            work.nodes_of(WorkNodeKind::Notice)
                .await
                .expect("nodes")
                .is_empty()
        );
        if format == BoardFormat::Compact {
            assert_eq!(count(&board, "SELECT count(*) FROM work_notices"), 0);
        }
    }
}

#[tokio::test]
async fn read_marks_are_kept_across_a_reopen_and_marking_twice_writes_nothing() {
    for format in BOARD_FORMATS {
        let board = board(format);
        let work = open(&board).await;
        let a = terminal("claude", NoticeKind::Finished);
        let b = terminal("codex", NoticeKind::Finished);
        for n in [&a, &b] {
            work.notice_add(n.clone()).await.expect("add");
        }
        let before = work.notices().await.expect("list");

        assert_eq!(work.notices_read(&[a.key]).await.expect("read"), 1);
        assert_eq!(work.notices_read(&[a.key]).await.expect("again"), 0);
        assert_eq!(work.notices_read(&[Uuid::new_v4()]).await.expect("none"), 0);

        let after = open(&board).await.notices().await.expect("list");
        let of = |key: Uuid| after.iter().find(|n| n.key == key).expect("kept");
        assert!(of(a.key).record.read, "{format:?}");
        assert!(!of(b.key).record.read, "{format:?}");
        // Marking read is a new version of the same notice: same key, same time.
        let was = before.iter().find(|n| n.key == a.key).expect("was");
        assert_ne!(of(a.key).uuid, was.uuid);
        assert_eq!(of(a.key).record.at, was.record.at);
        let untouched = before.iter().find(|n| n.key == b.key).expect("was");
        assert_eq!(
            of(b.key),
            untouched,
            "{format:?}: an unread notice is kept as it was"
        );
    }
}

#[tokio::test]
async fn a_notice_that_could_not_say_what_it_points_to_is_refused_before_any_write() {
    for format in BOARD_FORMATS {
        let board = board(format);
        let work = open(&board).await;
        let refused = [
            NewNotice {
                agent: "  ".to_owned(),
                ..terminal("claude", NoticeKind::Finished)
            },
            // A board notice opens its question; without one it opens nothing.
            NewNotice {
                question_id: None,
                ..question("q")
            },
            // A terminal's notice never opens a question.
            NewNotice {
                question_id: Some("hylla.work@main/question/q3".to_owned()),
                ..terminal("claude", NoticeKind::Attention)
            },
            NewNotice {
                question_id: Some(" ".to_owned()),
                ..question("q")
            },
            NewNotice {
                title: Some(String::new()),
                ..terminal("claude", NoticeKind::Finished)
            },
            NewNotice {
                origin: Some(String::new()),
                ..terminal("claude", NoticeKind::Finished)
            },
        ];
        for bad in refused {
            let err = work.notice_add(bad.clone()).await.expect_err("refused");
            assert!(
                matches!(err, WorkError::BadNotice { .. }),
                "{format:?}: {bad:?} gave {err}"
            );
        }
        assert!(work.notices().await.expect("list").is_empty());
    }
}

/// Two devices clearing and reading the same notices at once: each write
/// lands whole or is retried against what is there, and none fails.
#[tokio::test]
async fn racing_clears_and_reads_from_two_handles_all_settle() {
    for format in BOARD_FORMATS {
        let board = board(format);
        let one = open(&board).await;
        let two = open(&board).await;
        let mut keys = Vec::new();
        for _ in 0..30 {
            let n = terminal("claude", NoticeKind::Finished);
            keys.push(n.key);
            one.notice_add(n).await.expect("add");
        }
        let (cleared_one, read, cleared_two) = tokio::join!(
            one.notices_clear(&keys[..20]),
            two.notices_read(&keys),
            two.notices_clear(&keys[10..]),
        );
        let cleared = cleared_one.expect("clear one") + cleared_two.expect("clear two");
        read.expect("read");
        assert_eq!(cleared, 30, "{format:?}: every notice cleared exactly once");
        assert!(one.notices().await.expect("list").is_empty());
    }
}

/// What the graph tables hold: `(nodes, edges, snapshots)` rows.
fn graph_rows(board: &Board) -> (i64, i64, i64) {
    (
        count(board, "SELECT count(*) FROM nodes"),
        count(board, "SELECT count(*) FROM edges"),
        count(board, "SELECT count(*) FROM snapshots"),
    )
}

#[tokio::test]
async fn on_compact_a_notice_is_a_row_and_never_a_node() {
    let board = board(BoardFormat::Compact);
    let work = open(&board).await;
    let graph = graph_rows(&board);
    let mark = work.high_water().await.expect("high water");
    let n = terminal("claude", NoticeKind::Attention);
    let kept = work.notice_add(n.clone()).await.expect("add");
    assert_eq!(kept.key, n.key);
    assert_eq!(count(&board, "SELECT count(*) FROM work_notices"), 1);
    assert_eq!(
        count(
            &board,
            &format!(
                "SELECT count(*) FROM work_notices WHERE key = x'{}' AND uuid = '{}'",
                n.key.simple(),
                kept.uuid
            )
        ),
        1,
        "the row is keyed by the notice and carries its version"
    );
    assert_eq!(graph_rows(&board), graph, "no node, edge or snapshot");
    assert_eq!(work.high_water().await.expect("high water"), mark);
    assert!(
        work.nodes_of(WorkNodeKind::Notice)
            .await
            .expect("nodes")
            .is_empty()
    );
}

/// A clear deletes the row, so the key is free again. A Legacy board refuses
/// the key for good. The phone's saved add is the one caller that can send a
/// cleared key again; card edge-phone-saved-bell-add-replays-cleared-notice-2026-11-12.
#[tokio::test]
async fn on_compact_clearing_deletes_the_row() {
    for format in BOARD_FORMATS {
        let board = board(format);
        let work = open(&board).await;
        let n = terminal("claude", NoticeKind::Finished);
        work.notice_add(n.clone()).await.expect("add");
        let twice = work.notice_add(n.clone()).await;
        assert!(
            matches!(&twice, Err(WorkError::AlreadyExists { id })
                if *id == work.id_for(WorkNodeKind::Notice, &n.key.to_string()).expect("id")),
            "{format:?}: a live key is refused on both formats: {twice:?}"
        );
        assert_eq!(work.notices_clear(&[n.key]).await.expect("clear"), 1);
        if format == BoardFormat::Compact {
            assert_eq!(count(&board, "SELECT count(*) FROM work_notices"), 0);
        }
        assert_eq!(work.notices_clear(&[n.key]).await.expect("again"), 0);

        let again = work.notice_add(n.clone()).await;
        match format {
            BoardFormat::Lean => unreachable!("no board suite runs over Lean"),
            BoardFormat::Compact => {
                again.expect("a cleared key is free again on Compact");
                let listed = work.notices().await.expect("list");
                assert_eq!(
                    listed.iter().map(|n| n.key).collect::<Vec<_>>(),
                    vec![n.key]
                );
            }
            BoardFormat::Legacy => {
                assert!(
                    matches!(again, Err(WorkError::AlreadyExists { .. })),
                    "a cleared key is refused for good on Legacy: {again:?}"
                );
                assert!(work.notices().await.expect("list").is_empty());
            }
        }
    }
}

#[tokio::test]
async fn on_compact_a_read_mark_sets_read_and_renews_rev_once() {
    let board = board(BoardFormat::Compact);
    let work = open(&board).await;
    let n = terminal("claude", NoticeKind::Finished);
    let kept = work.notice_add(n.clone()).await.expect("add");
    let row = |board: &Board| -> (i64, String) {
        rusqlite::Connection::open(board.path.as_std_path())
            .expect("raw")
            .query_row(
                &format!(
                    "SELECT read, uuid FROM work_notices WHERE key = x'{}'",
                    n.key.simple()
                ),
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("row")
    };
    assert_eq!(row(&board), (0, kept.uuid.to_string()));
    assert_eq!(work.notices_read(&[n.key, n.key]).await.expect("read"), 1);
    let (read, renewed) = row(&board);
    assert_eq!(read, 1);
    assert_ne!(renewed, kept.uuid.to_string(), "a new version");
    assert!(Uuid::parse_str(&renewed).is_ok_and(|u| u.get_version_num() == 4));
    assert_eq!(work.notices_read(&[n.key]).await.expect("again"), 0);
    assert_eq!(row(&board), (1, renewed), "marking twice writes nothing");
}

#[tokio::test]
async fn on_compact_a_notice_takes_no_user_read() {
    let device = ReadDevice::new("0123456789abcdef0123456789abcdef").expect("device");
    let person = Author::new(DEVELOPER).expect("person");
    for format in BOARD_FORMATS {
        let board = board(format);
        let work = open(&board).await;
        let kept = work
            .notice_add(terminal("claude", NoticeKind::Finished))
            .await
            .expect("add");
        let edges = count(&board, "SELECT count(*) FROM edges");
        let read = work
            .record_user_read(&kept.id, &device, UserReadAction::Read, &person)
            .await;
        match format {
            BoardFormat::Lean => unreachable!("no board suite runs over Lean"),
            BoardFormat::Compact => {
                assert!(
                    matches!(read, Err(WorkError::BadUserRead { .. })),
                    "{read:?}"
                );
                assert_eq!(
                    count(
                        &board,
                        "SELECT count(*) FROM nodes WHERE kind = 'work.user_read'"
                    ),
                    0
                );
                assert_eq!(count(&board, "SELECT count(*) FROM edges"), edges);
            }
            // The control: a Legacy notice is a node, which takes one.
            BoardFormat::Legacy => {
                read.expect("a Legacy notice takes a user read");
                assert_eq!(
                    count(
                        &board,
                        "SELECT count(*) FROM nodes WHERE kind = 'work.user_read'"
                    ),
                    1
                );
            }
        }
    }
}

#[tokio::test]
async fn notice_writes_on_compact_move_data_version_but_not_the_change_number() {
    let board = board(BoardFormat::Compact);
    let work = open(&board).await;
    let watcher = open(&board).await;
    let n = terminal("claude", NoticeKind::Finished);
    let mark = work.high_water().await.expect("high water");
    let mut seen = watcher
        .data_version()
        .await
        .expect("token")
        .expect("a file reader");
    for (what, write) in [("add", 0), ("read", 1), ("clear", 2)] {
        match write {
            0 => drop(work.notice_add(n.clone()).await.expect("add")),
            1 => assert_eq!(work.notices_read(&[n.key]).await.expect("read"), 1),
            _ => assert_eq!(work.notices_clear(&[n.key]).await.expect("clear"), 1),
        }
        assert_eq!(work.high_water().await.expect("high water"), mark, "{what}");
        assert_eq!(
            watcher.high_water().await.expect("high water"),
            mark,
            "{what}"
        );
        let now = watcher
            .data_version()
            .await
            .expect("token")
            .expect("a file reader");
        assert_ne!(now, seen, "{what}: another handle sees the file change");
        seen = now;
    }
}

#[tokio::test]
async fn a_compact_graph_handed_its_store_whole_refuses_notices() {
    for format in BOARD_FORMATS {
        let board = board(format);
        let store = open_sqlite_at(&board.path, &cascade())
            .await
            .expect("store");
        let work = WorkGraph::from_storage(Arc::new(store) as Arc<dyn Storage>)
            .await
            .expect("graph");
        assert_eq!(work.format(), format);
        let n = terminal("claude", NoticeKind::Finished);
        let added = work.notice_add(n.clone()).await;
        let listed = work.notices().await;
        let read = work.notices_read(&[n.key]).await;
        let cleared = work.notices_clear(&[n.key]).await;
        match format {
            BoardFormat::Lean => unreachable!("no board suite runs over Lean"),
            BoardFormat::Compact => {
                for (what, refused) in [
                    ("add", added.err()),
                    ("list", listed.err()),
                    ("read", read.err()),
                    ("clear", cleared.err()),
                ] {
                    assert!(
                        matches!(
                            refused,
                            Some(WorkError::CompactNeedsTheBoardFile {
                                feature: "bell notices"
                            })
                        ),
                        "{what}: {refused:?}"
                    );
                }
                assert_eq!(count(&board, "SELECT count(*) FROM work_notices"), 0);
                assert_eq!(
                    count(
                        &board,
                        "SELECT count(*) FROM nodes WHERE kind = 'work.notice'"
                    ),
                    0
                );
            }
            BoardFormat::Legacy => {
                added.expect("add");
                assert_eq!(listed.expect("list").len(), 1);
                assert_eq!(read.expect("read"), 1);
                assert_eq!(cleared.expect("clear"), 1);
            }
        }
    }
}
