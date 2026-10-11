//! The bell's notices: kept in `work.db` until the person clears them or opens
//! what they point to, with no limit on how many. Real SQLite, through the
//! public surface only, reopened from the file to stand in for a relaunch.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_work::{NewNotice, NoticeKind, NoticeSource, WorkError, WorkGraph, WorkNodeKind};
use uuid::Uuid;

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

fn path(dir: &tempfile::TempDir) -> Utf8PathBuf {
    Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path")
}

async fn open(dir: &tempfile::TempDir) -> WorkGraph {
    WorkGraph::open_at(&path(dir), &cascade())
        .await
        .expect("open work graph")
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
    let dir = tempfile::tempdir().expect("tempdir");
    let first = terminal("claude", NoticeKind::Attention);
    let second = question("hylla.work@main/question/q1");
    let third = NewNotice {
        read: true,
        ..terminal("codex", NoticeKind::Finished)
    };
    {
        let work = open(&dir).await;
        for n in [&first, &second, &third] {
            work.notice_add(n.clone()).await.expect("add");
        }
    }

    let work = open(&dir).await;
    let kept = work.notices().await.expect("list");
    let keys: Vec<Uuid> = kept.iter().map(|n| n.key).collect();
    assert_eq!(keys, vec![third.key, second.key, first.key], "newest first");

    let q = &kept[1];
    assert_eq!(q.record.kind, NoticeKind::Question);
    assert_eq!(q.record.agent, "orchestrator");
    assert_eq!(q.record.title.as_deref(), Some("Which lane?"));
    assert_eq!(
        q.record.question_id.as_deref(),
        Some("hylla.work@main/question/q1")
    );
    assert!(!q.record.read);
    let t = &kept[2];
    assert_eq!(t.record.source, NoticeSource::Terminal);
    assert_eq!((t.record.tab_id, t.record.leaf_id), (3, 7));
    assert_eq!(
        (t.record.session, t.record.shell_pid),
        (Some(41), Some(9001))
    );
    assert_eq!(t.record.origin.as_deref(), Some("page-a"));
    assert!(kept[0].record.read, "a notice written as read stays read");
    // Every row carries a uuid of its own version, beside the key.
    assert!(kept.iter().all(|n| !n.uuid.is_nil() && n.uuid != n.key));
    assert!(
        time::OffsetDateTime::parse(&t.record.at, &time::format_description::well_known::Rfc3339)
            .is_ok()
    );
}

/// The old in-app list dropped everything past fifty without a word. The
/// stored list keeps every notice until it is cleared.
#[tokio::test]
async fn no_notice_is_dropped_however_many_there_are() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    for _ in 0..120 {
        work.notice_add(terminal("claude", NoticeKind::Finished))
            .await
            .expect("add");
    }
    assert_eq!(open(&dir).await.notices().await.expect("list").len(), 120);
}

#[tokio::test]
async fn a_cleared_notice_is_gone_for_good_and_the_rest_stay() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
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

    let left: Vec<Uuid> = open(&dir)
        .await
        .notices()
        .await
        .expect("list")
        .iter()
        .map(|n| n.key)
        .collect();
    assert_eq!(left, vec![c.key, a.key]);

    // Clear all: every key the person was shown, in one write.
    assert_eq!(work.notices_clear(&[a.key, c.key]).await.expect("all"), 2);
    assert!(open(&dir).await.notices().await.expect("list").is_empty());
    assert!(
        work.nodes_of(WorkNodeKind::Notice)
            .await
            .expect("nodes")
            .is_empty()
    );
}

#[tokio::test]
async fn read_marks_are_kept_across_a_reopen_and_marking_twice_writes_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let a = terminal("claude", NoticeKind::Finished);
    let b = terminal("codex", NoticeKind::Finished);
    for n in [&a, &b] {
        work.notice_add(n.clone()).await.expect("add");
    }
    let before = work.notices().await.expect("list");

    assert_eq!(work.notices_read(&[a.key]).await.expect("read"), 1);
    assert_eq!(work.notices_read(&[a.key]).await.expect("again"), 0);
    assert_eq!(work.notices_read(&[Uuid::new_v4()]).await.expect("none"), 0);

    let after = open(&dir).await.notices().await.expect("list");
    let of = |key: Uuid| after.iter().find(|n| n.key == key).expect("kept");
    assert!(of(a.key).record.read);
    assert!(!of(b.key).record.read);
    // Marking read is a new version of the same notice: same key, same time.
    let was = before.iter().find(|n| n.key == a.key).expect("was");
    assert_ne!(of(a.key).uuid, was.uuid);
    assert_eq!(of(a.key).record.at, was.record.at);
}

#[tokio::test]
async fn a_notice_that_could_not_say_what_it_points_to_is_refused_before_any_write() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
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
            "{bad:?} gave {err}"
        );
    }
    assert!(work.notices().await.expect("list").is_empty());
}

/// Two devices clearing and reading the same notices at once: each write
/// lands whole or is retried against what is there, and none fails.
#[tokio::test]
async fn racing_clears_and_reads_from_two_handles_all_settle() {
    let dir = tempfile::tempdir().expect("tempdir");
    let one = open(&dir).await;
    let two = open(&dir).await;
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
    assert_eq!(cleared, 30, "every notice cleared exactly once");
    assert!(one.notices().await.expect("list").is_empty());
}
