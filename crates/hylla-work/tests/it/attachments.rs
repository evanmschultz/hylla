//! A file attached to a card or a comment is a reference: the work graph keeps
//! its path, size, hash and media type, hands the bytes back only by
//! attachment id and only while they still hash the same, and never writes a
//! copy of them anywhere.

use std::path::{Path, PathBuf};

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_work::{
    AttachPolicy, AttachmentFile, Author, DeclaredColumns, NewCard, NewWorkNode, WorkEdgeKind,
    WorkError, WorkGraph, WorkNodeKind,
};

/// A PNG header followed by a payload no other file in the data dir holds.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\nattachment-payload-5c1d0a9f";

fn policy() -> AttachPolicy {
    AttachPolicy::new(std::num::NonZeroU64::new(1024 * 1024).expect("non-zero"))
}

async fn open(data: &Path) -> WorkGraph {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("shipped definition"));
    let path = Utf8PathBuf::from_path_buf(data.join("work.db")).expect("utf8 path");
    WorkGraph::open_at(&path, &cascade).await.expect("open")
}

fn orch() -> Author {
    Author::new("orchestrator").expect("author")
}

async fn board_card(work: &WorkGraph) -> hylla_work::WorkNode {
    work.create_card(
        NewCard {
            key: "shots".into(),
            author: orch(),
            title: "Screenshots".into(),
            column: "todo".into(),
            body: "see the files".into(),
            to: Vec::new(),
        },
        &DeclaredColumns::new(["todo"]).expect("columns"),
    )
    .await
    .expect("card")
}

/// Every file under `dir`, recursively.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).expect("read_dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.push(path);
            }
        }
    }
    out
}

/// No file in `dir` holds the payload: not as a whole file, and not inside
/// one (a blob in the database would be the second).
fn assert_no_copy(dir: &Path) {
    let needle = &PNG[8..];
    for path in files_under(dir) {
        let bytes = std::fs::read(&path).expect("read");
        assert!(
            !bytes.windows(needle.len()).any(|w| w == needle),
            "{} holds a copy of the attached bytes",
            path.display()
        );
    }
}

#[tokio::test]
async fn attach_list_and_read_round_trip_without_a_copy() {
    let data = tempfile::tempdir().expect("data dir");
    let outside = tempfile::tempdir().expect("desktop dir");
    let shot = outside.path().join("shot.png");
    std::fs::write(&shot, PNG).expect("write png");
    let work = open(data.path()).await;
    let card = board_card(&work).await;
    let comment = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "c1".into(),
                author: orch(),
                body: "here".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, card.id.clone())],
        )
        .await
        .expect("comment");

    let file = AttachmentFile::probe(&shot, None, &policy()).expect("probe");
    let on_card = work
        .attach(&card.id, orch(), file.clone())
        .await
        .expect("attach");
    let on_comment = work
        .attach(&comment.id, orch(), file)
        .await
        .expect("attach to comment");

    let listed = work.attachments_of(&card.id).await.expect("list");
    assert_eq!(listed.len(), 1);
    let meta = listed[0].attachment.as_ref().expect("file");
    assert_eq!(meta.media_type(), "image/png");
    assert_eq!(meta.size(), PNG.len() as u64);
    assert_eq!(
        meta.path(),
        std::fs::canonicalize(&shot)
            .expect("canon")
            .to_str()
            .expect("utf8")
    );
    assert_eq!(
        listed[0].uuid, on_card.uuid,
        "each attachment row has its uuid"
    );
    assert_eq!(
        work.attachments_of(&comment.id).await.expect("list")[0].id,
        on_comment.id
    );

    let (node, bytes) = work
        .read_attachment(&on_card.id, &policy())
        .await
        .expect("read");
    assert_eq!(bytes, PNG);
    assert_eq!(node.id, on_card.id);

    assert_no_copy(data.path());
}

/// "When added" is shown on every file, and `work.db` keeps no clock time, so
/// the record carries it: written when the file is attached, in UTC, and the
/// same after the graph is opened again.
#[tokio::test]
async fn the_time_a_file_was_attached_is_kept_in_utc() {
    use time::OffsetDateTime;
    use time::format_description::well_known::Rfc3339;

    let data = tempfile::tempdir().expect("data dir");
    let outside = tempfile::tempdir().expect("desktop dir");
    let shot = outside.path().join("shot.png");
    std::fs::write(&shot, PNG).expect("write png");
    let probed = AttachmentFile::probe(&shot, None, &policy()).expect("probe");
    assert_eq!(probed.added_at(), None, "a probe has not attached anything");

    let before = OffsetDateTime::now_utc().replace_nanosecond(0).expect("ns");
    let id = {
        let work = open(data.path()).await;
        let card = board_card(&work).await;
        work.attach(&card.id, orch(), probed)
            .await
            .expect("attach")
            .id
    };
    let after = OffsetDateTime::now_utc();

    let work = open(data.path()).await;
    let node = work.attachment(&id).await.expect("read back");
    let file = node.attachment.expect("file");
    let at = file.added_at().expect("a time is recorded");
    assert!(at.ends_with('Z'), "UTC, not a local offset: {at}");
    let parsed = OffsetDateTime::parse(at, &Rfc3339).expect("RFC 3339");
    assert!(
        before <= parsed && parsed <= after,
        "{at} is not between {before} and {after}"
    );
    assert_eq!(
        file.folder(),
        std::fs::canonicalize(outside.path())
            .expect("canon")
            .to_str()
            .expect("utf8"),
        "where it was saved is the folder holding it"
    );
}

#[tokio::test]
async fn a_missing_file_is_refused_and_nothing_is_written() {
    let data = tempfile::tempdir().expect("data dir");
    let work = open(data.path()).await;
    let card = board_card(&work).await;
    let missing = data.path().join("never-made.png");
    let err = AttachmentFile::probe(&missing, None, &policy()).unwrap_err();
    assert!(err.to_string().contains("no file exists there"), "{err}");
    assert!(
        work.attachments_of(&card.id)
            .await
            .expect("list")
            .is_empty()
    );
    assert!(
        work.nodes_of(WorkNodeKind::Attachment)
            .await
            .expect("nodes")
            .is_empty()
    );
}

#[tokio::test]
async fn only_an_attachment_id_reads_a_file() {
    let data = tempfile::tempdir().expect("data dir");
    let work = open(data.path()).await;
    let card = board_card(&work).await;
    for id in [
        card.id.clone(),
        work.id_for(WorkNodeKind::Attachment, "never-attached")
            .expect("id"),
    ] {
        let err = work.read_attachment(&id, &policy()).await.unwrap_err();
        assert!(
            matches!(err, WorkError::UnknownAttachment { .. }),
            "{id}: {err:?}"
        );
    }
}

#[tokio::test]
async fn a_changed_or_deleted_file_is_refused_with_a_plain_message() {
    let data = tempfile::tempdir().expect("data dir");
    let outside = tempfile::tempdir().expect("desktop dir");
    let shot = outside.path().join("shot.png");
    std::fs::write(&shot, PNG).expect("write png");
    let work = open(data.path()).await;
    let card = board_card(&work).await;
    let attached = work
        .attach(
            &card.id,
            orch(),
            AttachmentFile::probe(&shot, None, &policy()).expect("probe"),
        )
        .await
        .expect("attach");

    let mut edited = PNG.to_vec();
    *edited.last_mut().expect("byte") ^= 1;
    std::fs::write(&shot, &edited).expect("edit");
    let changed = work
        .read_attachment(&attached.id, &policy())
        .await
        .unwrap_err();
    assert!(
        matches!(changed, WorkError::AttachmentChanged { .. }),
        "{changed:?}"
    );
    assert!(
        changed
            .to_string()
            .contains("changed since it was attached"),
        "{changed}"
    );

    std::fs::remove_file(&shot).expect("delete");
    let gone = work
        .read_attachment(&attached.id, &policy())
        .await
        .unwrap_err();
    assert!(matches!(gone, WorkError::AttachmentGone { .. }), "{gone:?}");
    assert!(gone.to_string().contains("moved or deleted"), "{gone}");
}

/// Runs `f` on its own thread and says whether it answered within `limit`.
/// A thread stuck opening `fifo` is freed by opening the write end, so the
/// test fails instead of hanging.
#[cfg(unix)]
fn answers_within<T: Send + 'static>(
    limit: std::time::Duration,
    fifo: &Path,
    f: impl FnOnce() -> T + Send + 'static,
) -> bool {
    let (tx, rx) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        // A late answer after the timeout has no receiver left; that is the
        // failure the caller already reports.
        let _ = tx.send(f());
    });
    let answered = rx.recv_timeout(limit).is_ok();
    if !answered {
        // The reader is blocked in open(2); a writer lets it through.
        drop(std::fs::OpenOptions::new().write(true).open(fifo));
    }
    worker.join().expect("worker");
    answered
}

#[cfg(unix)]
fn mkfifo(path: &Path) {
    let made = std::process::Command::new("mkfifo")
        .arg(path)
        .status()
        .expect("mkfifo runs");
    assert!(made.success(), "mkfifo {}", path.display());
}

mod real_program {
    use super::*;

    /// A path that is a named pipe is refused at attach time, never waited on.
    /// Opening a FIFO for reading blocks until a writer appears, so an unguarded
    /// open hangs the call forever.
    #[cfg(unix)]
    #[test]
    fn attaching_a_named_pipe_is_refused_rather_than_waited_on() {
        let outside = tempfile::tempdir().expect("desktop dir");
        let pipe = outside.path().join("pipe.png");
        mkfifo(&pipe);
        let probed = pipe.clone();
        assert!(
            answers_within(std::time::Duration::from_secs(5), &pipe, move || {
                AttachmentFile::probe(&probed, None, &policy()).is_err()
            }),
            "probing a named pipe hung instead of refusing"
        );
    }

    /// An attached file swapped for a named pipe afterwards is refused, never
    /// waited on: the phone's call must answer.
    #[cfg(unix)]
    #[test]
    fn an_attachment_swapped_for_a_named_pipe_is_refused_rather_than_waited_on() {
        let limit = std::time::Duration::from_secs(5);
        let outside = tempfile::tempdir().expect("desktop dir");
        let shot = outside.path().join("shot.png");
        std::fs::write(&shot, PNG).expect("write png");
        let file = AttachmentFile::probe(&shot, None, &policy()).expect("probe");
        std::fs::remove_file(&shot).expect("remove");
        mkfifo(&shot);
        assert!(
            answers_within(limit, &shot, move || file.read_verified(&policy()).is_err()),
            "reading an attachment swapped for a named pipe hung instead of refusing"
        );
    }
}

/// A symlink swapped in after attaching, pointing at a file that was never
/// attached, never yields that file's bytes.
#[cfg(unix)]
#[test]
fn a_symlink_swapped_in_after_attaching_never_serves_its_target() {
    let outside = tempfile::tempdir().expect("desktop dir");
    let shot = outside.path().join("shot.png");
    std::fs::write(&shot, PNG).expect("write png");
    let secret = outside.path().join("secret");
    // Same length as the attachment, so only the hash can tell them apart.
    std::fs::write(&secret, vec![b's'; PNG.len()]).expect("secret");
    let file = AttachmentFile::probe(&shot, None, &policy()).expect("probe");
    std::fs::remove_file(&shot).expect("remove");
    std::os::unix::fs::symlink(&secret, &shot).expect("symlink");
    let err = file.read_verified(&policy()).unwrap_err();
    assert!(
        matches!(err, WorkError::AttachmentChanged { .. }),
        "{err:?}"
    );
}

/// BREAK-STAGE RED: a file whose name ENDS in `.env`
/// holds secrets as surely as `.env` does, and is refused like it.
#[test]
fn break_red_a_file_named_like_prod_dot_env_is_never_attached() {
    let dir = tempfile::tempdir().expect("dir");
    for name in ["prod.env", "app.ENV"] {
        let env = dir.path().join(name);
        std::fs::write(&env, "KEY=secret").expect("write");
        let err = AttachmentFile::probe(&env, None, &policy())
            .expect_err(&format!("{name} is a .env file and must be refused"));
        assert!(
            matches!(err, WorkError::AttachmentPath { .. }),
            "{name}: {err:?}"
        );
    }
    let example = dir.path().join(".env.example");
    std::fs::write(&example, "KEY=").expect("write");
    assert!(
        AttachmentFile::probe(&example, None, &policy()).is_ok(),
        ".env.example is not a secret"
    );
}

/// BREAK-STAGE RED: macOS reaches every file on the data volume twice, once
/// as `/Users/…` and once through the `/System/Volumes/Data` firmlink, and
/// `realpath` keeps whichever form it was given. A refused folder named by
/// one form is reached by the other.
#[cfg(target_os = "macos")]
#[test]
fn break_red_a_refused_folder_is_refused_through_the_data_volume_firmlink() {
    let dir = tempfile::tempdir().expect("dir");
    let keys = dir.path().join("keys");
    std::fs::create_dir(&keys).expect("keys");
    std::fs::write(keys.join("id"), "private").expect("key");
    let real = std::fs::canonicalize(keys.join("id")).expect("canonical");
    let firm = Path::new("/System/Volumes/Data").join(real.strip_prefix("/").expect("absolute"));
    assert!(
        firm.is_file(),
        "precondition: {} reaches the key",
        firm.display()
    );
    let err = AttachmentFile::probe(&firm, None, &policy().refusing_dir(&keys))
        .expect_err("the refused folder's key, reached through the firmlink");
    assert!(matches!(err, WorkError::AttachmentPath { .. }), "{err:?}");
}

/// BREAK-STAGE RED: the same firmlink names a path inside `~/.ssh` that the
/// `~/.ssh` rule does not see. The name used exists nowhere, so nothing in
/// the developer's `~/.ssh` is opened; the refusal must name `~/.ssh`, as it
/// does for `~/.ssh/<name>` itself.
#[cfg(target_os = "macos")]
#[test]
fn break_red_nothing_under_ssh_is_attached_through_the_data_volume_firmlink() {
    let ssh = hylla_config::user_ssh_dir().expect("home folder");
    let ssh = std::fs::canonicalize(&ssh).unwrap_or(ssh);
    assert!(
        ssh.starts_with("/Users"),
        "precondition: ~/.ssh is on the data volume"
    );
    let firm = Path::new("/System/Volumes/Data")
        .join(ssh.strip_prefix("/").expect("absolute"))
        .join("hylla-never-a-real-key");
    let err = AttachmentFile::probe(&firm, None, &policy()).unwrap_err();
    assert!(err.to_string().contains("~/.ssh"), "{err}");
}

/// BREAK-STAGE RED: a folder the user may pass through but not list (mode
/// `--x`) holds files the user can read, and the operating system reads them.
/// Opening each folder on the way for READING refuses them as "permission
/// denied"; opening it only to search (`O_SEARCH` on macOS, `O_PATH` on
/// Linux) would not, and still never follows a link.
#[cfg(unix)]
#[test]
fn break_red_a_readable_file_in_a_search_only_folder_is_attached() {
    use std::os::unix::fs::PermissionsExt;

    /// Gives the folder its listing back, even when the test fails, so the
    /// scratch folder can be removed.
    struct Restore(PathBuf);
    impl Drop for Restore {
        fn drop(&mut self) {
            // A folder left unlistable only costs the scratch cleanup.
            let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
        }
    }

    let dir = tempfile::tempdir().expect("dir");
    let search_only = dir.path().join("search-only");
    std::fs::create_dir(&search_only).expect("folder");
    let file = search_only.join("notes.txt");
    std::fs::write(&file, "fine").expect("file");
    std::fs::set_permissions(&search_only, std::fs::Permissions::from_mode(0o311))
        .expect("search-only");
    let _restore = Restore(search_only.clone());
    assert_eq!(
        std::fs::read(&file).expect("precondition: the user can read the file"),
        b"fine"
    );
    let attached = AttachmentFile::probe(&file, None, &policy());
    assert!(
        attached.is_ok(),
        "a file the user can read must attach: {attached:?}"
    );
}

/// Hylla's own data folder holds its databases and the phone's pairing keys.
/// When a setting puts it outside the home folder, as a dev or test data dir
/// does, the home rules no longer cover it; the work graph still refuses every
/// file in it, at attach and at every read, by any path to it.
#[tokio::test]
async fn nothing_in_hyllas_own_data_folder_is_attached_or_read() {
    let data = tempfile::tempdir().expect("data dir");
    let secret = data.path().join("pairing-key.bin");
    std::fs::write(&secret, "private").expect("key");
    let work = open(data.path()).await;
    let card = board_card(&work).await;
    let file = AttachmentFile::probe(&secret, None, &policy()).expect("the probe alone allows it");

    let err = work
        .attach(&card.id, orch(), file.clone())
        .await
        .expect_err("a file in Hylla's data folder");
    assert!(
        matches!(&err, WorkError::AttachmentPath { reason, .. } if reason.contains("Hylla's own data folder")),
        "{err:?}"
    );
    #[cfg(target_os = "macos")]
    {
        let real = std::fs::canonicalize(&secret).expect("canonical");
        let firm = Path::new("/System/Volumes/Data").join(real.strip_prefix("/").expect("abs"));
        let by_firmlink = AttachmentFile::probe(&firm, None, &policy()).expect("probe");
        let err = work
            .attach(&card.id, orch(), by_firmlink)
            .await
            .expect_err("the same folder by its second path");
        assert!(matches!(err, WorkError::AttachmentPath { .. }), "{err:?}");
    }

    // A record that reached the graph some other way is still never served.
    let unguarded = WorkGraph::from_storage(work.storage().clone())
        .await
        .expect("same storage, no folder");
    let node = unguarded
        .attach(&card.id, orch(), file)
        .await
        .expect("a graph with no folder has nothing to refuse");
    let err = work
        .read_attachment(&node.id, &policy())
        .await
        .expect_err("read back through the folder's own graph");
    assert!(
        matches!(&err, WorkError::AttachmentRefused { reason, .. } if reason.contains("Hylla's own data folder")),
        "{err:?}"
    );
}

#[tokio::test]
async fn an_attachment_on_a_run_or_a_missing_node_is_refused() {
    let data = tempfile::tempdir().expect("data dir");
    let outside = tempfile::tempdir().expect("desktop dir");
    let shot = outside.path().join("a.txt");
    std::fs::write(&shot, "x").expect("write");
    let work = open(data.path()).await;
    let run = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Run,
                key: "r".into(),
                author: orch(),
                body: "wf".into(),
                to: Vec::new(),
            },
            &[],
        )
        .await
        .expect("run");
    let file = AttachmentFile::probe(&shot, None, &policy()).expect("probe");
    let on_run = work
        .attach(&run.id, orch(), file.clone())
        .await
        .unwrap_err();
    assert!(
        matches!(on_run, WorkError::IllegalEdge { .. }),
        "{on_run:?}"
    );
    let missing = work.id_for(WorkNodeKind::Card, "nope").expect("id");
    let on_missing = work.attach(&missing, orch(), file).await.unwrap_err();
    assert!(
        matches!(on_missing, WorkError::UnknownRef { .. }),
        "{on_missing:?}"
    );
}

/// Pictures attached one per question are read as numbered: the first
/// attached is listed first. An attachment's id is minted at random, so id
/// order is a shuffle; eight files leave a pass by chance at 1 in 40,320.
/// The card moving between attaches gives the card a new version, which must
/// not reorder what hangs on it.
#[tokio::test]
async fn attachments_and_thread_entries_list_in_the_order_they_were_added() {
    let data = tempfile::tempdir().expect("data dir");
    let outside = tempfile::tempdir().expect("desktop dir");
    let work = open(data.path()).await;
    let columns = DeclaredColumns::new(["todo", "doing"]).expect("columns");
    let mut card = work
        .create_card(
            NewCard {
                key: "eleven".into(),
                author: orch(),
                title: "Eleven choices".into(),
                column: "todo".into(),
                body: "one picture each".into(),
                to: Vec::new(),
            },
            &columns,
        )
        .await
        .expect("card");
    let names: Vec<String> = (1..=8).map(|n| format!("choice-{n:02}.png")).collect();
    for (n, name) in names.iter().enumerate() {
        let path = outside.path().join(name);
        std::fs::write(&path, format!("picture {n}")).expect("write");
        work.attach(
            &card.id,
            orch(),
            AttachmentFile::probe(&path, None, &policy()).expect("probe"),
        )
        .await
        .expect("attach");
        let to = if n % 2 == 0 { "doing" } else { "todo" };
        card = work
            .move_card(&card, orch(), to, &columns)
            .await
            .expect("move");
    }
    // Keys that sort backwards: id order would list the last comment first.
    let keys = ["c-z", "c-y", "c-x"];
    for key in keys {
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: key.into(),
                author: orch(),
                body: key.into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, card.id.clone())],
        )
        .await
        .expect("comment");
    }

    let listed = |nodes: Vec<hylla_work::WorkNode>| -> Vec<String> {
        nodes
            .iter()
            .map(|n| n.attachment.as_ref().expect("file").file_name().to_owned())
            .collect()
    };
    assert_eq!(
        listed(work.attachments_of(&card.id).await.expect("list")),
        names
    );
    let head = work.head().await.expect("head");
    assert_eq!(
        listed(head.attachments_of(&card.id).expect("head list")),
        names
    );
    let thread: Vec<String> = head
        .sources_into(&card.id, WorkEdgeKind::On)
        .iter()
        .map(|id| head.node(id).expect("comment").body)
        .collect();
    assert_eq!(thread, keys);
}

/// A card made with files is one write, and its files read back in the order
/// they were given, though they share one snapshot.
#[tokio::test]
async fn a_card_made_with_files_is_one_write_and_keeps_their_order() {
    let data = tempfile::tempdir().expect("data dir");
    let outside = tempfile::tempdir().expect("desktop dir");
    let work = open(data.path()).await;
    let names: Vec<String> = (0..12).map(|i| format!("shot-{i:02}.png")).collect();
    let files = names
        .iter()
        .map(|name| {
            let path = outside.path().join(name);
            std::fs::write(&path, PNG).expect("write png");
            AttachmentFile::probe(&path, None, &policy()).expect("probe")
        })
        .collect();
    let before = work.high_water().await.expect("mark");
    let (card, attached) = work
        .create_card_with_files(
            NewCard {
                key: "made-with".into(),
                author: orch(),
                title: "Made with files".into(),
                column: "todo".into(),
                body: String::new(),
                to: Vec::new(),
            },
            &DeclaredColumns::new(["todo"]).expect("columns"),
            files,
        )
        .await
        .expect("card");
    let after = work.high_water().await.expect("mark");
    let scale = hylla_model::Snapshot::SCALE;
    assert_eq!(
        after.value() / scale - before.value() / scale,
        1,
        "one write"
    );
    assert_eq!(attached.len(), names.len());
    let listed: Vec<String> = work
        .attachments_of(&card.id)
        .await
        .expect("list")
        .iter()
        .map(|n| n.body.clone())
        .collect();
    assert_eq!(listed, names);
}
