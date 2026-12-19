//! Settling the files saved for a send (`UploadPart::send`): once the send's
//! comment is written, whether now or by an earlier try, or once the send has
//! waited past the declared keep, each file saved for it that nothing links is
//! removed and the send's record goes.
//!
//! Only a file the record names is ever removed, and never one any attachment
//! on the board points at, whoever attached it.

use std::collections::HashSet;
use std::time::SystemTime;

use hylla_settings::{SettingsDb, SettingsError};
use hylla_work::{WorkError, WorkGraph, WorkNodeKind};

/// Why a send's files were not settled.
#[derive(Debug, thiserror::Error)]
pub enum UnsentUploadError {
    /// The record or the declared keep could not be read or written.
    #[error(transparent)]
    Settings(#[from] SettingsError),
    /// The board's attachments could not be read.
    #[error(transparent)]
    Work(#[from] WorkError),
    /// No keep is declared, so no waiting send can be judged too old.
    #[error("no keep is declared for files saved for a send")]
    KeepUndeclared,
    /// A file saved for the send could not be removed; the record stays, so
    /// the next settling tries again.
    #[error("could not remove {path}, saved for a send that never linked it: {source}")]
    Remove {
        /// The file.
        path: String,
        /// The failure.
        #[source]
        source: std::io::Error,
    },
}

/// Every file an attachment on the board points at now.
async fn linked_paths(work: &WorkGraph) -> Result<HashSet<String>, WorkError> {
    Ok(work
        .nodes_of(WorkNodeKind::Attachment)
        .await?
        .into_iter()
        .filter_map(|node| node.attachment.map(|file| file.path().to_owned()))
        .collect())
}

/// Removes each file saved for the send `key` that nothing links, then
/// forgets the send. Answers how many files went. A key with nothing saved
/// settles to nothing.
///
/// # Errors
/// Reading the record or the board, or removing a file; a failed removal
/// keeps the record.
pub async fn settle(
    work: &WorkGraph,
    settings: &SettingsDb,
    key: &str,
) -> Result<usize, UnsentUploadError> {
    let Some(unsent) = settings.unsent_upload(key).await? else {
        return Ok(0);
    };
    let linked = linked_paths(work).await?;
    let stray: Vec<String> = unsent
        .paths
        .into_iter()
        .filter(|path| !linked.contains(path))
        .collect();
    let removed = tokio::task::spawn_blocking(move || {
        let mut removed = 0;
        for path in stray {
            match std::fs::remove_file(&path) {
                Ok(()) => removed += 1,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(source) => return Err(UnsentUploadError::Remove { path, source }),
            }
        }
        Ok(removed)
    })
    .await
    .map_err(|e| UnsentUploadError::Remove {
        path: String::new(),
        source: std::io::Error::other(e.to_string()),
    })??;
    settings.unsent_upload_forget(key).await?;
    Ok(removed)
}

/// Settles every send that has waited past the declared keep, as of now.
/// Answers how many files went.
///
/// # Errors
/// [`UnsentUploadError::KeepUndeclared`], or as [`settle`].
pub async fn sweep(work: &WorkGraph, settings: &SettingsDb) -> Result<usize, UnsentUploadError> {
    sweep_at(work, settings, SystemTime::now()).await
}

/// [`sweep`] as of `now`.
pub(crate) async fn sweep_at(
    work: &WorkGraph,
    settings: &SettingsDb,
    now: SystemTime,
) -> Result<usize, UnsentUploadError> {
    sweep_others_at(work, settings, now, None).await
}

/// [`sweep_at`], leaving the send `own` alone: a send in progress settles its
/// own files once it is written, so its copy is never swept out from under it.
async fn sweep_others_at(
    work: &WorkGraph,
    settings: &SettingsDb,
    now: SystemTime,
    own: Option<&str>,
) -> Result<usize, UnsentUploadError> {
    let waited = settings
        .unsent_uploads_past_keep(now)
        .await?
        .ok_or(UnsentUploadError::KeepUndeclared)?;
    let mut removed = 0;
    for unsent in waited {
        if own == Some(unsent.key.as_str()) {
            continue;
        }
        removed += settle(work, settings, &unsent.key).await?;
    }
    Ok(removed)
}

/// [`settle`] where a send has just been written: the send itself stands
/// whatever happens here, and a file left behind is settled again by the
/// next sweep, so a failure is logged rather than refused.
pub(crate) async fn settle_logged(work: &WorkGraph, settings: &SettingsDb, key: &str) {
    if let Err(e) = settle(work, settings, key).await {
        tracing::warn!(key, error = %e, "a sent marked copy's leftover files were not removed");
    }
}

/// [`sweep`] before a file is saved for a send: the save does not wait on
/// files other sends left, and the next save sweeps again, so a failure is
/// logged. A file this send saved before and the sweep removes is saved again.
pub(crate) async fn sweep_logged(work: &WorkGraph, settings: &SettingsDb) {
    if let Err(e) = sweep(work, settings).await {
        tracing::warn!(error = %e, "files saved for sends that never landed were not swept");
    }
}

/// [`sweep`] of every send but `own`, beside the send `own`: that send does
/// not wait on files other sends left, and the next send sweeps again, so a
/// failure is logged.
pub(crate) async fn sweep_others_logged(
    work: &WorkGraph,
    settings: &SettingsDb,
    now: SystemTime,
    own: &str,
) {
    if let Err(e) = sweep_others_at(work, settings, now, Some(own)).await {
        tracing::warn!(error = %e, "files saved for sends that never landed were not swept");
    }
}

/// A phone's marked copy sent over the real upload and comment paths, with
/// the send dropped at each point a link or a kill can drop it.
#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use hylla_storage_sqlite::SqliteStorage;
    use hylla_work::Author;

    use super::*;
    use crate::attachment_save::{SavedAttachment, UploadPart, UploadStep, Uploads};
    use crate::card_write::{CardWriteError, card_comment_at, card_create};
    use crate::dto::{CardCommentRequest, CardCreateRequest, MarkupCopy, MarkupOriginal};

    const SEND: &str = "0f1e2d3c-4b5a-4968-8776-655443322110";
    const DEFAULT: &str = "planner";
    const ORIGINAL: &[u8] = b"\x89PNG\r\n\x1a\noriginal";
    const INKED: &[u8] = b"\x89PNG\r\n\x1a\ninked";

    struct Scene {
        _root: tempfile::TempDir,
        project: PathBuf,
        folder: PathBuf,
        work: WorkGraph,
        settings: SettingsDb,
        uploads: Uploads,
        card_id: String,
        original_id: String,
    }

    /// A git project with a card holding `shot.png`, on settings as a fresh
    /// install declares them.
    async fn scene() -> Scene {
        let storage = SqliteStorage::open_in_memory_as(hylla_storage_sqlite::StoreRole::Work)
            .await
            .expect("open");
        let work = WorkGraph::from_storage(std::sync::Arc::new(storage))
            .await
            .expect("schema");
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_attachment_limits()
            .await
            .expect("limits");
        settings
            .seed_default_attachment_folder()
            .await
            .expect("folder");
        settings
            .seed_default_unsent_upload_keep()
            .await
            .expect("keep");
        settings
            .board_recipients_set(&hylla_settings::BoardRecipients {
                default: vec![DEFAULT.to_owned()],
            })
            .await
            .expect("recipients");
        settings
            .vocab_column_declare("todo", 1000)
            .await
            .expect("todo");
        let root = tempfile::tempdir().expect("root");
        let project = std::fs::canonicalize(root.path())
            .expect("real")
            .join("project");
        std::fs::create_dir_all(project.join(".git")).expect("git");
        let folder = project.join(".hylla/attachments");
        std::fs::create_dir_all(&folder).expect("folder");
        let shot = folder.join("shot.png");
        std::fs::write(&shot, ORIGINAL).expect("shot");
        let card = card_create(
            &work,
            &settings,
            &developer(),
            CardCreateRequest {
                key: "11111111-2222-4333-8444-555555555555".to_owned(),
                title: "Title cut off".to_owned(),
                body: "See the shot".to_owned(),
                column: "todo".to_owned(),
                to: Some(vec![DEFAULT.to_owned()]),
                attachments: vec![shot.display().to_string()],
                links: Vec::new(),
            },
        )
        .await
        .expect("card");
        let original_id = crate::work_board::kanban_card(&work, &card.card_id)
            .await
            .expect("read")
            .free_card
            .expect("card")
            .attachments[0]
            .attachment_id
            .clone();
        Scene {
            _root: root,
            project,
            folder,
            work,
            settings,
            uploads: Uploads::default(),
            card_id: card.card_id,
            original_id,
        }
    }

    fn developer() -> Author {
        Author::new("developer").expect("author")
    }

    impl Scene {
        /// The phone sends its copy for `send` in one part, under a fresh
        /// upload id, as a relaunched phone does.
        async fn upload(&self, upload: &str, bytes: &[u8]) -> SavedAttachment {
            self.upload_for(SEND, "shot-markup.png", upload, bytes)
                .await
        }

        /// As [`Self::upload`], for the send `send` under the name `name`.
        async fn upload_for(
            &self,
            send: &str,
            name: &str,
            upload: &str,
            bytes: &[u8],
        ) -> SavedAttachment {
            let part = UploadPart {
                upload: upload.to_owned(),
                dir: self.project.display().to_string(),
                name: name.to_owned(),
                offset: 0,
                total: bytes.len() as u64,
                send: Some(send.to_owned()),
            };
            match self
                .uploads
                .part(&self.work, &self.settings, part, bytes)
                .await
                .expect("saved")
            {
                UploadStep::Saved { saved } => saved,
                UploadStep::Receiving { .. } => panic!("one part is the whole file"),
            }
        }

        async fn comment(&self, path: &str) -> Result<String, CardWriteError> {
            self.comment_at(path, SystemTime::now()).await
        }

        /// As [`Self::comment`], with other sends' files swept as of `now`.
        async fn comment_at(&self, path: &str, now: SystemTime) -> Result<String, CardWriteError> {
            card_comment_at(
                &self.work,
                &self.settings,
                None,
                &developer(),
                CardCommentRequest {
                    card_id: self.card_id.clone(),
                    key: SEND.to_owned(),
                    text: "Cut off here".to_owned(),
                    to: Some(vec![DEFAULT.to_owned()]),
                    attachments: Vec::new(),
                    markups: vec![MarkupCopy {
                        path: path.to_owned(),
                        original: MarkupOriginal::Attachment {
                            attachment_id: self.original_id.clone(),
                        },
                    }],
                    label: None,
                    links: Vec::new(),
                },
                now,
            )
            .await
            .map(|made| made.node_id)
        }

        /// The names in the attachments folder, sorted.
        fn names(&self) -> Vec<String> {
            let mut names: Vec<String> = std::fs::read_dir(&self.folder)
                .expect("list")
                .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        }

        /// The marked copies on the card's comments, by file name.
        async fn sent_copies(&self) -> Vec<String> {
            crate::work_board::kanban_card(&self.work, &self.card_id)
                .await
                .expect("read")
                .free_card
                .expect("card")
                .comments
                .iter()
                .flat_map(|c| c.attachments.iter())
                .filter(|a| a.copy_of.is_some())
                .map(|a| a.file_name.clone())
                .collect()
        }
    }

    /// Files the person adds in a composer are saved for its send. One they
    /// take back out before sending is never linked, so it is removed from
    /// the disk once the comment or new card lands; the one they keep stays.
    #[tokio::test]
    async fn a_file_removed_before_sending_is_removed_once_the_send_lands() {
        let s = scene().await;
        let kept = s.upload_for(SEND, "kept.png", "u-kept", INKED).await;
        let dropped = s
            .upload_for(SEND, "dropped.png", "u-dropped", ORIGINAL)
            .await;
        card_comment_at(
            &s.work,
            &s.settings,
            None,
            &developer(),
            CardCommentRequest {
                card_id: s.card_id.clone(),
                key: SEND.to_owned(),
                text: "Only the one I kept".to_owned(),
                to: Some(vec![DEFAULT.to_owned()]),
                attachments: vec![kept.path.clone()],
                markups: Vec::new(),
                label: None,
                links: Vec::new(),
            },
            SystemTime::now(),
        )
        .await
        .expect("comment");
        assert!(Path::new(&kept.path).exists(), "the file sent stays");
        assert!(
            !Path::new(&dropped.path).exists(),
            "the file taken out goes"
        );

        const CARD: &str = "22222222-3333-4444-8555-666666666666";
        let on_card = s.upload_for(CARD, "card.png", "u-card", INKED).await;
        let taken_out = s.upload_for(CARD, "out.png", "u-out", ORIGINAL).await;
        card_create(
            &s.work,
            &s.settings,
            &developer(),
            CardCreateRequest {
                key: CARD.to_owned(),
                title: "A new card".to_owned(),
                body: "b".to_owned(),
                column: "todo".to_owned(),
                to: Some(vec![DEFAULT.to_owned()]),
                attachments: vec![on_card.path.clone()],
                links: Vec::new(),
            },
        )
        .await
        .expect("card");
        assert!(Path::new(&on_card.path).exists());
        assert!(
            !Path::new(&taken_out.path).exists(),
            "a new card's file taken out goes too"
        );
    }

    /// The reported drop: the copy is uploaded, the comment never written
    /// (the desktop froze, the phone was killed), and after a relaunch the
    /// phone sends again under a new upload id. The desktop answers with the
    /// copy it already holds: one file, never `(2)`, and nothing left over.
    #[tokio::test]
    async fn a_send_dropped_after_its_upload_reuses_the_saved_copy() {
        let s = scene().await;
        let first = s.upload("u-before-kill", INKED).await;
        assert_eq!(s.names(), ["shot-markup.png", "shot.png"]);

        let again = s.upload("u-after-relaunch", INKED).await;
        assert_eq!(again, first, "the copy already saved, not a second one");
        assert_eq!(s.names(), ["shot-markup.png", "shot.png"], "no (2)");

        s.comment(&again.path).await.expect("sent");
        assert_eq!(s.sent_copies().await, ["shot-markup.png"]);
        assert_eq!(s.names(), ["shot-markup.png", "shot.png"]);
        assert_eq!(
            s.settings.unsent_upload(SEND).await.expect("read"),
            None,
            "a landed send is settled"
        );
    }

    /// The link dropped while the desktop was saving the copy, after it named
    /// the file and before every byte was in it (seen on the simulator: the
    /// desktop frozen as the file appeared, the phone killed). The retry
    /// finishes that same file rather than saving a numbered second one.
    #[tokio::test]
    async fn a_save_cut_off_part_way_is_finished_by_the_retry() {
        let s = scene().await;
        let cut = s.folder.join("shot-markup.png");
        for written in [0, 4] {
            std::fs::write(&cut, &INKED[..written]).expect("an unfinished save");
            s.settings
                .unsent_upload_record(SEND, cut.to_str().expect("utf8"))
                .await
                .expect("recorded before its bytes");
            let again = s.upload(&format!("u-retry-{written}"), INKED).await;
            assert_eq!(again.path, cut.display().to_string(), "{written} bytes in");
            assert_eq!(std::fs::read(&cut).expect("finished"), INKED);
            assert_eq!(s.names(), ["shot-markup.png", "shot.png"], "no (2)");
            std::fs::remove_file(&cut).expect("next case");
        }
    }

    /// The comment landed but its reply never reached the phone: the phone
    /// sends again, is told it is already saved, and the file its second try
    /// saved is removed. The copy the comment links stays.
    #[tokio::test]
    async fn a_send_that_landed_unseen_and_is_tried_again_leaves_nothing() {
        let s = scene().await;
        let first = s.upload("u-1", INKED).await;
        s.comment(&first.path).await.expect("landed");

        let retried = s.upload("u-2", INKED).await;
        let refused = s.comment(&retried.path).await.expect_err("already saved");
        assert!(
            matches!(refused, CardWriteError::AlreadySaved { .. }),
            "{refused:?}"
        );
        assert_eq!(s.names(), ["shot-markup.png", "shot.png"]);
        assert_eq!(s.sent_copies().await, ["shot-markup.png"]);
        assert_eq!(s.settings.unsent_upload(SEND).await.expect("read"), None);
    }

    /// The person saved the copy again between the drop and the retry: the
    /// new bytes are a new file, and the stale upload is removed once the
    /// comment links the new one.
    #[tokio::test]
    async fn a_copy_changed_before_the_retry_replaces_the_stale_upload() {
        let s = scene().await;
        s.upload("u-1", INKED).await;
        let changed = s.upload("u-2", b"\x89PNG\r\n\x1a\nINKED").await;
        assert_eq!(changed.file_name, "shot-markup (2).png");
        s.comment(&changed.path).await.expect("sent");
        assert_eq!(s.names(), ["shot-markup (2).png", "shot.png"]);
    }

    /// A send never tried again, its markup discarded on the phone or the
    /// phone never back: its copy stays through the declared keep, then the
    /// next sweep removes it. A file an attachment points at is never
    /// removed, even one recorded for a send.
    #[tokio::test]
    async fn an_upload_never_linked_goes_once_its_keep_has_passed() {
        let s = scene().await;
        let stray = s.upload("u-1", INKED).await;
        let now = SystemTime::now();
        let hours = |h: u64| Duration::from_secs(h * 3600);

        assert_eq!(
            sweep_at(&s.work, &s.settings, now + hours(23))
                .await
                .expect("sweep"),
            0
        );
        assert!(Path::new(&stray.path).exists(), "kept within the keep");

        let shot = s.folder.join("shot.png").display().to_string();
        s.settings
            .unsent_upload_record(SEND, &shot)
            .await
            .expect("a recorded file that is attached");
        assert_eq!(
            sweep_at(&s.work, &s.settings, now + hours(25))
                .await
                .expect("sweep"),
            1
        );
        assert_eq!(s.names(), ["shot.png"], "the attached original stays");
        assert_eq!(s.settings.unsent_upload(SEND).await.expect("read"), None);
    }

    mod real_wait {
        use super::*;

        /// The link drops the moment the desktop names the copy's file: the
        /// phone's call is dropped there. The save still runs to its end, so the
        /// file is whole and recorded for the send, never an empty stray.
        ///
        /// One thread, so the call moves only when this test polls it and the
        /// save only when this test yields. A try whose save finished before its
        /// file was seen dropped nothing, so it is tried again under a new name.
        #[tokio::test(flavor = "current_thread")]
        async fn a_save_whose_link_drops_as_its_file_appears_still_finishes() {
            let s = scene().await;
            let bound = Duration::from_secs(10);
            let mut dropped = 0;
            for n in 0..20 {
                let send = format!("drop-{n}");
                let path = s.folder.join(format!("drop-{n}.png"));
                let part = UploadPart {
                    upload: format!("u-drop-{n}"),
                    dir: s.project.display().to_string(),
                    name: format!("drop-{n}.png"),
                    offset: 0,
                    total: INKED.len() as u64,
                    send: Some(send.clone()),
                };
                let until = std::time::Instant::now() + bound;
                // The call is dropped at the end of this block, as a dropped link
                // drops it.
                let cut = {
                    let mut call =
                        std::pin::pin!(s.uploads.part(&s.work, &s.settings, part, INKED));
                    loop {
                        if futures::poll!(call.as_mut()).is_ready() {
                            break false;
                        }
                        if path.exists() {
                            break true;
                        }
                        assert!(
                            std::time::Instant::now() < until,
                            "the save never named its file"
                        );
                        tokio::task::yield_now().await;
                    }
                };
                if !cut {
                    continue;
                }
                dropped += 1;
                let until = std::time::Instant::now() + bound;
                while std::fs::read(&path).ok().as_deref() != Some(INKED) {
                    assert!(
                        std::time::Instant::now() < until,
                        "a save dropped as its file appeared left {:?}",
                        std::fs::read(&path).ok()
                    );
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                assert_eq!(
                    s.settings
                        .unsent_upload(&send)
                        .await
                        .expect("read")
                        .map(|u| u.paths),
                    Some(vec![path.display().to_string()]),
                    "the finished file is recorded for its send"
                );
            }
            assert!(dropped > 0, "no try dropped its call while the save ran");
        }
    }

    /// The phone comes back after the keep has passed and sends the copy it
    /// saved a day ago. The sweep that send runs removes another send's stray,
    /// and never the copy this send is linking.
    #[tokio::test]
    async fn a_send_made_after_the_keep_keeps_the_copy_it_links() {
        let s = scene().await;
        let copy = s.upload("u-1", INKED).await;
        let other = s
            .upload_for(
                "a0b1c2d3-e4f5-4a6b-8c7d-8e9f0a1b2c3d",
                "other-markup.png",
                "u-other",
                INKED,
            )
            .await;
        let a_day_later = SystemTime::now() + Duration::from_secs(25 * 3600);

        s.comment_at(&copy.path, a_day_later).await.expect("sent");

        assert_eq!(
            std::fs::read(&copy.path).expect("the copy the comment links"),
            INKED
        );
        assert_eq!(s.sent_copies().await, ["shot-markup.png"]);
        assert!(
            !Path::new(&other.path).exists(),
            "another send's stray past its keep is swept"
        );
        assert_eq!(s.names(), ["shot-markup.png", "shot.png"]);
    }

    /// A second send names a file saved for an earlier send, as a composer
    /// does when new words follow a send that got no reply, its key changing
    /// while its file stays in the box.
    fn second_send_naming(s: &Scene, path: &str) -> CardCommentRequest {
        CardCommentRequest {
            card_id: s.card_id.clone(),
            key: "a0b1c2d3-e4f5-4a6b-8c7d-8e9f0a1b2c3d".to_owned(),
            text: "The words the person wrote".to_owned(),
            to: Some(vec![DEFAULT.to_owned()]),
            attachments: vec![path.to_owned()],
            markups: Vec::new(),
            label: None,
            links: Vec::new(),
        }
    }

    /// The earlier send's keep has passed, so the sweep beside this send
    /// removes its file. The refusal comes before anything is written, so the
    /// person keeps their words: a comment pointing at a removed file reads as
    /// sent while its file can never open.
    #[tokio::test]
    async fn a_file_swept_beside_the_send_naming_it_refuses_and_writes_nothing() {
        let s = scene().await;
        let file = s.upload("u-earlier", INKED).await;
        let a_day_later = SystemTime::now() + Duration::from_secs(25 * 3600);

        let refused = card_comment_at(
            &s.work,
            &s.settings,
            None,
            &developer(),
            second_send_naming(&s, &file.path),
            a_day_later,
        )
        .await
        .expect_err("a comment naming a file its own sweep removes must not be written");

        assert!(
            matches!(refused, CardWriteError::Attachment(_)),
            "{refused:?}"
        );
        assert!(
            crate::card_write::card_write_refusal(&refused)
                .error
                .contains("file"),
            "the refusal names the file as the reason"
        );
        assert!(!Path::new(&file.path).exists(), "the sweep took the file");
        let card = crate::work_board::kanban_card(&s.work, &s.card_id)
            .await
            .expect("read")
            .free_card
            .expect("card");
        assert!(card.comments.is_empty(), "no comment was written");
    }

    /// Within the keep, the same file attaches under the second send, and the
    /// next sweep leaves it because the board now points at it.
    #[tokio::test]
    async fn a_file_within_its_keep_attaches_under_a_second_send() {
        let s = scene().await;
        let file = s.upload("u-earlier", INKED).await;
        let now = SystemTime::now();
        let hours = |h: u64| Duration::from_secs(h * 3600);

        card_comment_at(
            &s.work,
            &s.settings,
            None,
            &developer(),
            second_send_naming(&s, &file.path),
            now + hours(1),
        )
        .await
        .expect("attached");

        assert!(Path::new(&file.path).exists(), "the file stays");
        let card = crate::work_board::kanban_card(&s.work, &s.card_id)
            .await
            .expect("read")
            .free_card
            .expect("card");
        assert_eq!(card.comments.len(), 1);
        assert_eq!(card.comments[0].attachments.len(), 1);
        assert_eq!(card.comments[0].attachments[0].file_name, file.file_name);

        sweep_at(&s.work, &s.settings, now + hours(25))
            .await
            .expect("sweep");
        assert!(
            Path::new(&file.path).exists(),
            "a file the board points at outlives its first send's keep"
        );
    }

    /// Without a declared keep no file is saved for a send, since none could
    /// ever be removed, and nothing is swept.
    #[tokio::test]
    async fn without_a_declared_keep_nothing_is_saved_for_a_send() {
        let s = scene().await;
        s.settings
            .setting_delete(hylla_settings::UNSENT_UPLOAD_KEEP_KEY)
            .await
            .expect("undeclare");
        let part = UploadPart {
            upload: "u-1".to_owned(),
            dir: s.project.display().to_string(),
            name: "shot-markup.png".to_owned(),
            offset: 0,
            total: INKED.len() as u64,
            send: Some(SEND.to_owned()),
        };
        let err = s
            .uploads
            .part(&s.work, &s.settings, part, INKED)
            .await
            .expect_err("no keep");
        assert!(
            matches!(
                err,
                crate::attachment_save::AttachmentSaveError::UnsentKeepUndeclared
            ),
            "{err:?}"
        );
        assert_eq!(s.names(), ["shot.png"]);
        assert!(matches!(
            sweep(&s.work, &s.settings).await,
            Err(UnsentUploadError::KeepUndeclared)
        ));
    }
}
