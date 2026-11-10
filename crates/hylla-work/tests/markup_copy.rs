//! A marked copy is sent on a comment, in the same write as the comment, and
//! points straight at the file it was made from (DL-585 items 1, 2 and 6).
//!
//! Real `work.db` on disk, real files: what is checked is what a reader of
//! the board gets back.

use std::path::Path;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_work::{
    AttachPolicy, AttachmentFile, Author, CopyOf, DeclaredColumns, NewAttachment, NewCard,
    NewWorkNode, WorkEdgeKind, WorkError, WorkGraph, WorkNode, WorkNodeKind,
};

fn policy() -> AttachPolicy {
    AttachPolicy::new(std::num::NonZeroU64::new(1024 * 1024).expect("non-zero"))
}

async fn open(data: &Path) -> WorkGraph {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("shipped definition"));
    let path = Utf8PathBuf::from_path_buf(data.join("work.db")).expect("utf8 path");
    // As every process opens it, so a second handle's write waits its turn.
    let declared = hylla_config::resolve_storage_write_contention(&cascade).expect("contention");
    let budget = hylla_settings::OpenLockBudget::from_declared(&declared).expect("budget");
    let settings = hylla_settings::SettingsDb::open_with_lock_budget(
        path.with_file_name("settings.db"),
        budget,
    )
    .await
    .expect("settings.db");
    WorkGraph::open_at(&path, &cascade)
        .await
        .expect("open")
        .with_board_settings(&settings)
        .await
        .expect("board settings")
}

fn person() -> Author {
    Author::new("developer").expect("author")
}

fn file(dir: &Path, name: &str, bytes: &[u8]) -> AttachmentFile {
    let path = dir.join(name);
    std::fs::write(&path, bytes).expect("write");
    AttachmentFile::probe(&path, None, &policy()).expect("probe")
}

async fn card(work: &WorkGraph, key: &str) -> WorkNode {
    work.create_card(
        NewCard {
            key: key.into(),
            author: person(),
            title: format!("Card {key}"),
            column: "todo".into(),
            body: "see the files".into(),
            to: Vec::new(),
        },
        &DeclaredColumns::new(["todo"]).expect("columns"),
    )
    .await
    .expect("card")
}

fn comment(key: &str) -> NewWorkNode {
    NewWorkNode {
        kind: WorkNodeKind::Comment,
        key: key.into(),
        author: person(),
        body: "The title is cut off here".into(),
        to: vec!["builder".into()],
    }
}

fn copy(of: CopyOf, f: AttachmentFile) -> NewAttachment {
    NewAttachment {
        file: f,
        copy_of: Some(of),
    }
}

async fn attachment_count(work: &WorkGraph) -> usize {
    work.nodes_of(WorkNodeKind::Attachment)
        .await
        .expect("attachments")
        .len()
}

/// The copy hangs on the comment and points at the original on the card; the
/// comment, the copy and both links are ONE write: one snapshot band, shared
/// by every row it made.
#[tokio::test]
async fn a_copy_of_a_file_on_the_card_lands_with_its_comment_in_one_write() {
    let data = tempfile::tempdir().expect("data");
    let desk = tempfile::tempdir().expect("desk");
    let work = open(data.path()).await;
    let card = card(&work, "c1").await;
    let original = work
        .attach(
            &card.id,
            person(),
            file(desk.path(), "shot.png", b"\x89PNGorig"),
        )
        .await
        .expect("original");

    let before = work.high_water().await.expect("mark");
    let (said, files) = work
        .comment_with_files(
            comment("k1"),
            &card.id,
            vec![copy(
                CopyOf::Attached(original.id.clone()),
                file(desk.path(), "shot-markup.png", b"\x89PNGinked"),
            )],
        )
        .await
        .expect("sent");
    let after = work.high_water().await.expect("mark");

    assert_eq!(
        after.value() / hylla_model::Snapshot::SCALE
            - before.value() / hylla_model::Snapshot::SCALE,
        1,
        "the comment and its file are one write"
    );
    let on_comment = work.attachments_of(&said.id).await.expect("files");
    assert_eq!(on_comment.len(), 1);
    assert_eq!(on_comment[0].id, files[0].id);
    assert_eq!(on_comment[0].body, "shot-markup.png");
    assert_eq!(
        work.copy_of(&files[0].id).await.expect("read"),
        Some(original.id.clone())
    );
    assert_eq!(work.copy_of(&original.id).await.expect("read"), None);
    let comment_at = work.node_version(&said.id).await.expect("v").window;
    let copy_at = work.node_version(&files[0].id).await.expect("v").window;
    assert_eq!(comment_at.version_start, copy_at.version_start);

    let head = work.head().await.expect("head");
    assert_eq!(
        head.copy_of(&files[0].id).expect("read").map(|n| n.id),
        Some(original.id)
    );
}

/// A file not yet on the card goes on the comment beside its copy, and the
/// copy points at it (DL-585 item 6).
#[tokio::test]
async fn an_original_not_on_the_card_is_sent_beside_its_copy() {
    let data = tempfile::tempdir().expect("data");
    let desk = tempfile::tempdir().expect("desk");
    let work = open(data.path()).await;
    let card = card(&work, "c2").await;

    let (said, files) = work
        .comment_with_files(
            comment("k2"),
            &card.id,
            vec![
                NewAttachment {
                    file: file(desk.path(), "notes.pdf", b"%PDF-orig"),
                    copy_of: None,
                },
                copy(
                    CopyOf::Earlier(0),
                    file(desk.path(), "notes-markup.pdf", b"%PDF-inked"),
                ),
            ],
        )
        .await
        .expect("sent");
    let on_comment = work.attachments_of(&said.id).await.expect("files");
    assert_eq!(
        on_comment
            .iter()
            .map(|n| n.body.as_str())
            .collect::<Vec<_>>(),
        ["notes.pdf", "notes-markup.pdf"]
    );
    assert_eq!(
        work.copy_of(&files[1].id).await.expect("read"),
        Some(files[0].id.clone())
    );
}

/// A copy may point at a file anywhere in the card's thread, such as one an
/// agent attached to its own comment.
#[tokio::test]
async fn a_copy_of_a_file_on_another_comment_of_the_card_is_taken() {
    let data = tempfile::tempdir().expect("data");
    let desk = tempfile::tempdir().expect("desk");
    let work = open(data.path()).await;
    let card = card(&work, "c3").await;
    let theirs = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "theirs".into(),
                author: Author::new("builder").expect("author"),
                body: "here is the screen".into(),
                to: vec!["developer".into()],
            },
            &[(WorkEdgeKind::On, card.id.clone())],
        )
        .await
        .expect("their comment");
    let shot = work
        .attach(
            &theirs.id,
            theirs.author.clone(),
            file(desk.path(), "s.png", b"\x89PNGs"),
        )
        .await
        .expect("their file");
    let (_, files) = work
        .comment_with_files(
            comment("k3"),
            &card.id,
            vec![copy(
                CopyOf::Attached(shot.id.clone()),
                file(desk.path(), "s-markup.png", b"\x89PNGm"),
            )],
        )
        .await
        .expect("sent");
    assert_eq!(
        work.copy_of(&files[0].id).await.expect("read"),
        Some(shot.id)
    );
}

/// Every refused original is refused before anything is written: a file on
/// another card, something that is not a file, and a copy of itself or of a
/// later file.
#[tokio::test]
async fn a_refused_original_writes_nothing() {
    let data = tempfile::tempdir().expect("data");
    let desk = tempfile::tempdir().expect("desk");
    let work = open(data.path()).await;
    let here = card(&work, "here").await;
    let there = card(&work, "there").await;
    let elsewhere = work
        .attach(
            &there.id,
            person(),
            file(desk.path(), "other.png", b"\x89PNGo"),
        )
        .await
        .expect("a file on the other card");
    let files_before = attachment_count(&work).await;

    let inked = || file(desk.path(), "x-markup.png", b"\x89PNGx");
    let err = work
        .comment_with_files(
            comment("r1"),
            &here.id,
            vec![copy(CopyOf::Attached(elsewhere.id.clone()), inked())],
        )
        .await
        .expect_err("on another card");
    assert!(
        matches!(&err, WorkError::CopyOfElsewhere { original, card }
            if *original == elsewhere.id && *card == here.id),
        "{err:?}"
    );

    let err = work
        .comment_with_files(
            comment("r1"),
            &here.id,
            vec![copy(CopyOf::Attached(here.id.clone()), inked())],
        )
        .await
        .expect_err("a card is not a file");
    assert!(
        matches!(err, WorkError::UnknownAttachment { .. }),
        "{err:?}"
    );

    let mine = work
        .attach(
            &here.id,
            person(),
            file(desk.path(), "mine.png", b"\x89PNGmine"),
        )
        .await
        .expect("a file on this card");
    let files_before = files_before + 1;
    let err = work
        .comment_with_files(
            comment("r1"),
            &here.id,
            vec![copy(
                CopyOf::Attached(mine.id.clone()),
                AttachmentFile::probe(&desk.path().join("mine.png"), None, &policy())
                    .expect("the original again"),
            )],
        )
        .await
        .expect_err("the original is not its own copy");
    assert!(matches!(err, WorkError::CopyIsOriginal { .. }), "{err:?}");

    for (index_of, files) in [
        (0, vec![copy(CopyOf::Earlier(0), inked())]),
        (
            1,
            vec![
                NewAttachment {
                    file: inked(),
                    copy_of: Some(CopyOf::Earlier(1)),
                },
                NewAttachment {
                    file: inked(),
                    copy_of: None,
                },
            ],
        ),
    ] {
        let err = work
            .comment_with_files(comment("r1"), &here.id, files)
            .await
            .expect_err("not earlier");
        assert!(
            matches!(err, WorkError::CopyOfNotEarlier { index: 0, of } if of == index_of),
            "{err:?}"
        );
    }

    assert!(
        work.node(&work.id_for(WorkNodeKind::Comment, "r1").expect("id"))
            .await
            .is_err(),
        "no comment was written"
    );
    assert_eq!(
        attachment_count(&work).await,
        files_before,
        "no file was written"
    );
}

/// The same send again is refused whole: no second comment and no second
/// set of files.
#[tokio::test]
async fn sending_the_same_comment_again_adds_nothing() {
    let data = tempfile::tempdir().expect("data");
    let desk = tempfile::tempdir().expect("desk");
    let work = open(data.path()).await;
    let card = card(&work, "c4").await;
    let send = || {
        work.comment_with_files(
            comment("again"),
            &card.id,
            vec![NewAttachment {
                file: file(desk.path(), "a.png", b"\x89PNGa"),
                copy_of: None,
            }],
        )
    };
    send().await.expect("first");
    let files = attachment_count(&work).await;
    let err = send().await.expect_err("second");
    assert!(matches!(err, WorkError::AlreadyExists { .. }), "{err:?}");
    assert_eq!(attachment_count(&work).await, files);
}

/// Deleting the card takes the copy, its original and the link between them.
#[tokio::test]
async fn deleting_the_card_takes_the_copy_and_its_original() {
    let data = tempfile::tempdir().expect("data");
    let desk = tempfile::tempdir().expect("desk");
    let work = open(data.path()).await;
    let card = card(&work, "c5").await;
    let original = work
        .attach(&card.id, person(), file(desk.path(), "o.png", b"\x89PNGo"))
        .await
        .expect("original");
    let (said, files) = work
        .comment_with_files(
            comment("k5"),
            &card.id,
            vec![copy(
                CopyOf::Attached(original.id.clone()),
                file(desk.path(), "o-markup.png", b"\x89PNGm"),
            )],
        )
        .await
        .expect("sent");
    let card = work.node(&card.id).await.expect("card");
    let gone = work.delete_card(&card).await.expect("deleted");
    for id in [&said.id, &original.id, &files[0].id] {
        assert!(gone.nodes.contains(id), "{id} closed");
        assert!(work.node(id).await.is_err(), "{id} no longer open");
    }
}
