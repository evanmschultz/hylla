//! Marking up a card's file on the desktop (DL-585 item 3). The desktop app
//! has no markup tools of its own, so Hylla saves a copy of the file beside
//! it for another app (Preview on a Mac) to mark up. The original is never
//! written. Send waits until the copy's bytes change, which is the person
//! having saved there, and attaches the copy only then, as a marked copy of
//! the original (`CardCommentRequest::markups`).

use hylla_settings::SettingsDb;
use hylla_work::{AttachPolicy, AttachmentFile, WorkError, WorkGraph};

use crate::attachment_save::{
    self, AttachmentSaveError, AttachmentSaveRefusal, SavedAttachment, attachment_save_refusal,
};
use crate::work_board::{self, KanbanBoardError, attachment_refusal};

/// Why a copy to mark up was not made or read.
#[derive(Debug, thiserror::Error)]
pub enum MarkupCopyError {
    /// The original could not be read: not trusted, gone or changed.
    #[error(transparent)]
    Original(#[from] KanbanBoardError),
    /// The copy could not be saved. Boxed so a refusal stays a small error.
    #[error(transparent)]
    Save(Box<AttachmentSaveError>),
    /// The copy could not be read back.
    #[error(transparent)]
    Copy(#[from] WorkError),
}

impl From<AttachmentSaveError> for MarkupCopyError {
    fn from(e: AttachmentSaveError) -> Self {
        Self::Save(Box::new(e))
    }
}

/// `e` in words the person can act on.
#[must_use]
pub fn markup_copy_refusal(e: &MarkupCopyError) -> AttachmentSaveRefusal {
    match e {
        MarkupCopyError::Original(inner) => {
            let said = attachment_refusal(inner);
            AttachmentSaveRefusal {
                error: said.error,
                detail: said.detail,
                choose_folder_for: None,
                open_folder: None,
                choose_project: false,
                ..Default::default()
            }
        }
        MarkupCopyError::Save(inner) => attachment_save_refusal(inner),
        MarkupCopyError::Copy(inner) => AttachmentSaveRefusal {
            error: "Hylla could not read the marked copy.".to_owned(),
            detail: Some(inner.to_string()),
            choose_folder_for: None,
            open_folder: None,
            choose_project: false,
            ..Default::default()
        },
    }
}

/// The name a marked copy of `file_name` is saved under (DL-585 item 5):
/// `<name>-markup` with the original's extension.
#[must_use]
pub fn markup_name(file_name: &str) -> String {
    match file_name.rfind('.') {
        Some(dot) if dot > 0 => format!("{}-markup{}", &file_name[..dot], &file_name[dot..]),
        _ => format!("{file_name}-markup"),
    }
}

/// Saves a copy of attachment `attachment_id`, as its verified bytes, beside
/// it in its project's attachments folder, for another app to mark up. A
/// file the person has not trusted is refused as an open would be.
///
/// The copy is saved for the send `send`, the key its comment is written
/// under: a copy that send never links, because the person discarded it or
/// walked away, is removed when the send settles.
///
/// # Errors
/// [`MarkupCopyError::Original`] for an original that cannot be read, or
/// [`MarkupCopyError::Save`] for a copy that cannot be saved.
pub async fn markup_copy(
    work: &WorkGraph,
    settings: &SettingsDb,
    attachment_id: &str,
    send: &str,
) -> Result<SavedAttachment, MarkupCopyError> {
    if !hylla_settings::is_send_key(send) {
        return Err(AttachmentSaveError::Upload {
            name: String::new(),
            reason: format!("{send:?} is not a send key: 1 to 64 letters, digits or dashes"),
        }
        .into());
    }
    let (original, bytes) = work_board::attachment_read(work, settings, attachment_id).await?;
    let admitted = attachment_save::admit(
        work,
        settings,
        &original.folder,
        &markup_name(&original.file_name),
        bytes.len() as u64,
    )
    .await?;
    Ok(attachment_save::save_for_send(work, settings, admitted, bytes, send).await?)
}

/// The marked copy at `path` as it is now: Send waits until its hash is no
/// longer the one it was made with.
///
/// # Errors
/// [`MarkupCopyError::Save`] for an undeclared limit, or
/// [`MarkupCopyError::Copy`] for a file an attachment may not be read from.
pub async fn markup_copy_now(
    work: &WorkGraph,
    settings: &SettingsDb,
    path: &str,
) -> Result<SavedAttachment, MarkupCopyError> {
    let max = settings
        .attachment_limits()
        .await
        .map_err(AttachmentSaveError::from)?
        .ok_or(AttachmentSaveError::LimitsUndeclared)?
        .max_bytes;
    let policy = work.attach_policy(AttachPolicy::new(max));
    let path = std::path::PathBuf::from(path);
    let file = tokio::task::spawn_blocking(move || AttachmentFile::probe(&path, None, &policy))
        .await
        .map_err(|e| WorkError::AttachmentGone {
            path: String::new(),
            reason: format!("the read stopped: {e}"),
        })??;
    Ok(SavedAttachment::from(&file))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use hylla_storage_sqlite::SqliteStorage;
    use hylla_work::{Author, DeclaredColumns, NewCard};

    use super::*;

    #[test]
    fn a_copy_is_named_for_its_original() {
        assert_eq!(markup_name("shot.png"), "shot-markup.png");
        assert_eq!(markup_name("page.1.pdf"), "page.1-markup.pdf");
        assert_eq!(markup_name("README"), "README-markup");
        assert_eq!(markup_name(".hidden"), ".hidden-markup");
    }

    async fn work() -> WorkGraph {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Work)
            .await
            .expect("open");
        WorkGraph::from_storage(std::sync::Arc::new(storage))
            .await
            .expect("schema")
    }

    /// Settings as a fresh install declares them.
    async fn settings() -> SettingsDb {
        let db = SettingsDb::open_in_memory().await.expect("settings");
        db.seed_default_attachment_limits().await.expect("limits");
        db.seed_default_attachment_folder().await.expect("folder");
        db.seed_default_unsent_upload_keep().await.expect("keep");
        db
    }

    const SEND: &str = "0f1e2d3c-4b5a-4968-8776-655443322110";
    const OTHER_SEND: &str = "11111111-2222-4333-8444-555555555555";

    /// A git project with a trusted PNG on a card, in its attachments folder.
    async fn scene(
        work: &WorkGraph,
        settings: &SettingsDb,
        root: &Path,
    ) -> (String, std::path::PathBuf) {
        let project = std::fs::canonicalize(root).expect("real");
        std::fs::create_dir_all(project.join(".git")).expect("repo");
        let folder = project.join(".hylla/attachments");
        std::fs::create_dir_all(&folder).expect("folder");
        let shot = folder.join("shot.png");
        std::fs::write(&shot, b"\x89PNG\r\n\x1a\noriginal").expect("png");
        let card = work
            .create_card(
                NewCard {
                    key: "c".into(),
                    author: Author::new("orchestrator").expect("author"),
                    title: "Shot".into(),
                    column: "todo".into(),
                    body: String::new(),
                    to: Vec::new(),
                },
                &DeclaredColumns::new(["todo"]).expect("columns"),
            )
            .await
            .expect("card");
        let file = AttachmentFile::probe(
            &shot,
            None,
            &AttachPolicy::new(std::num::NonZeroU64::new(1 << 20).expect("nz")),
        )
        .expect("probe");
        let node = work
            .attach(&card.id, Author::new("developer").expect("a"), file)
            .await
            .expect("attach");
        crate::work_board::trust_own_file(
            settings,
            crate::work_board::file_of(&node).expect("file"),
        )
        .await
        .expect("trust");
        (node.id.as_str().to_owned(), shot)
    }

    /// The copy lands beside the original as `<name>-markup`, the original
    /// untouched; a second copy is numbered, never written over; a saved
    /// change is what moves its hash.
    #[tokio::test]
    async fn a_copy_is_saved_beside_its_original_and_its_change_is_seen() {
        let work = work().await;
        let settings = settings().await;
        let root = tempfile::tempdir().expect("root");
        let (id, shot) = scene(&work, &settings, root.path()).await;

        let copy = markup_copy(&work, &settings, &id, SEND)
            .await
            .expect("copy");
        assert_eq!(copy.file_name, "shot-markup.png");
        assert_eq!(
            Path::new(&copy.path).parent(),
            shot.parent(),
            "beside the original"
        );
        assert_eq!(
            std::fs::read(&copy.path).expect("copy"),
            b"\x89PNG\r\n\x1a\noriginal"
        );
        let retried = markup_copy(&work, &settings, &id, SEND)
            .await
            .expect("retried");
        assert_eq!(retried.path, copy.path, "one send makes one copy");
        let again = markup_copy(&work, &settings, &id, OTHER_SEND)
            .await
            .expect("again");
        assert_eq!(again.file_name, "shot-markup (2).png");

        let before = markup_copy_now(&work, &settings, &copy.path)
            .await
            .expect("hash");
        assert_eq!(before.sha256, copy.sha256);
        std::fs::write(&copy.path, b"\x89PNG\r\n\x1a\ninked").expect("save in Preview");
        let after = markup_copy_now(&work, &settings, &copy.path)
            .await
            .expect("hash");
        assert_ne!(after.sha256, copy.sha256);
        assert_eq!(
            std::fs::read(&shot).expect("original"),
            b"\x89PNG\r\n\x1a\noriginal",
            "the original is never written"
        );
    }

    /// A file the person has not trusted is not copied: a copy is an open.
    #[tokio::test]
    async fn an_untrusted_file_is_not_copied() {
        let work = work().await;
        let settings = settings().await;
        let root = tempfile::tempdir().expect("root");
        let (id, shot) = scene(&work, &settings, root.path()).await;
        settings
            .file_trust_revoke(shot.to_str().expect("utf8"))
            .await
            .expect("revoke");
        let err = markup_copy(&work, &settings, &id, SEND)
            .await
            .expect_err("untrusted");
        assert!(
            matches!(
                err,
                MarkupCopyError::Original(KanbanBoardError::AttachmentUntrusted(_))
            ),
            "{err:?}"
        );
        let names: Vec<String> = std::fs::read_dir(shot.parent().expect("folder"))
            .expect("list")
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["shot.png"], "no copy was saved");
    }
}
