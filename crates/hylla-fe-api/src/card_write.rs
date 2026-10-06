//! The person writes on the board: a new card, or a comment on one, each with
//! the files they added in the composer.
//!
//! Every check that can refuse runs before anything is written, files
//! included, so a refused card or comment leaves no node and no attachment.
//! Each file the person added is recorded as trusted: they chose it (DL-534
//! item 1). The composer names the card or comment with a key of its own, so
//! a send that got no reply and is sent again is refused as already saved
//! rather than saved twice.

use hylla_settings::{SettingsDb, SettingsError};
use hylla_storage::StorageError;
use hylla_work::{
    AttachmentFile, Author, DeclaredColumns, NewCard, NewWorkNode, WorkEdgeKind, WorkError,
    WorkGraph, WorkNode, WorkNodeKind,
};

use crate::attachment_save::{
    self, AttachmentSaveError, AttachmentSaveRefusal, attachment_save_refusal,
};
use crate::dto::{CardCommentRequest, CardCreateRequest, CardWriteOutcome};
use crate::work_board::{KanbanBoardError, declared_columns, file_of, trust_own_file};

/// Why a card or a comment was not written. Every refusal names what it
/// refused; none leaves a node behind.
#[derive(Debug, thiserror::Error)]
pub enum CardWriteError {
    /// A comment with no words.
    #[error("a comment must not be blank")]
    BlankText,
    /// The column asked for is not one the board declares.
    #[error("{column:?} is not a column on this board")]
    UndeclaredColumn {
        /// The column as given.
        column: String,
    },
    /// The id names no card on the board.
    #[error("no card {card_id:?} in work.db")]
    NotACard {
        /// The id as given.
        card_id: String,
    },
    /// The key was used before: this card or comment is already saved.
    #[error("{what} {key:?} is already saved")]
    AlreadySaved {
        /// `card` or `comment`.
        what: &'static str,
        /// The key as given.
        key: String,
    },
    /// A file was refused, before anything was written.
    #[error(transparent)]
    Attachment(Box<AttachmentSaveError>),
    /// Reading the declared columns failed.
    #[error(transparent)]
    Board(#[from] KanbanBoardError),
    /// Recording a file as trusted failed.
    #[error(transparent)]
    Settings(#[from] SettingsError),
    /// Work-graph failure, a refused title or key included.
    #[error(transparent)]
    Work(#[from] WorkError),
}

impl From<AttachmentSaveError> for CardWriteError {
    fn from(e: AttachmentSaveError) -> Self {
        Self::Attachment(Box::new(e))
    }
}

/// `e` in words the person writing can act on, with the full text behind
/// "More" where there is more to say.
#[must_use]
pub fn card_write_refusal(e: &CardWriteError) -> AttachmentSaveRefusal {
    let words = |error: &str, detail: Option<String>| AttachmentSaveRefusal {
        error: error.to_owned(),
        detail,
        choose_folder_for: None,
    };
    match e {
        CardWriteError::BlankText => words("Write something first.", None),
        CardWriteError::UndeclaredColumn { .. } => words(
            "That column is not on this board. Pick another.",
            Some(e.to_string()),
        ),
        CardWriteError::NotACard { .. } => words(
            "This card is no longer on the board, so nothing was saved.",
            Some(e.to_string()),
        ),
        CardWriteError::AlreadySaved { .. } => words(
            "This was already saved. Check the board before sending it again.",
            None,
        ),
        CardWriteError::Attachment(inner) => attachment_save_refusal(inner),
        CardWriteError::Work(WorkError::EmptyTitle) => words("Give the card a title.", None),
        CardWriteError::Work(WorkError::BadTitle { reason }) => words(
            "The title must be one line of plain text.",
            Some(format!("The title {reason}.")),
        ),
        CardWriteError::Board(_) | CardWriteError::Settings(_) | CardWriteError::Work(_) => {
            words("Hylla could not save this.", Some(e.to_string()))
        }
    }
}

/// Makes the card `request` describes, as `author`, with its files attached
/// to it. Nothing is written when the column is not declared, the title is
/// refused, or any file is.
///
/// # Errors
/// [`CardWriteError`] naming the refusal.
pub async fn card_create(
    work: &WorkGraph,
    settings: &SettingsDb,
    author: &Author,
    request: CardCreateRequest,
) -> Result<CardWriteOutcome, CardWriteError> {
    if request.title.trim().is_empty() {
        return Err(WorkError::EmptyTitle.into());
    }
    let declared = declared_columns(settings).await?;
    if !declared.iter().any(|c| c.name == request.column) {
        return Err(CardWriteError::UndeclaredColumn {
            column: request.column,
        });
    }
    let columns = DeclaredColumns::new(declared.into_iter().map(|c| c.name))?;
    let files = attachment_save::probe(work, settings, request.attachments).await?;
    let key = request.key;
    let card = work
        .create_card(
            NewCard {
                key: key.clone(),
                author: author.clone(),
                title: request.title,
                column: request.column,
                body: request.body,
            },
            &columns,
        )
        .await
        .map_err(|e| already_saved("card", &key, e))?;
    let attached = attach_all(work, settings, author, &card, files).await?;
    Ok(CardWriteOutcome {
        node_id: card.id.as_str().to_owned(),
        card_id: card.id.as_str().to_owned(),
        attached,
    })
}

/// Writes the comment `request` describes on its card, as `author`, with its
/// files attached to the comment. Nothing is written when the text is blank,
/// the card is not on the board, or any file is refused.
///
/// # Errors
/// [`CardWriteError`] naming the refusal.
pub async fn card_comment(
    work: &WorkGraph,
    settings: &SettingsDb,
    author: &Author,
    request: CardCommentRequest,
) -> Result<CardWriteOutcome, CardWriteError> {
    if request.text.trim().is_empty() {
        return Err(CardWriteError::BlankText);
    }
    let not_a_card = || CardWriteError::NotACard {
        card_id: request.card_id.clone(),
    };
    let card_id = crate::parse_node_id(&request.card_id).map_err(|_| not_a_card())?;
    let card = match work.node(&card_id).await {
        Ok(node) if node.kind == WorkNodeKind::Card => node,
        Ok(_) | Err(WorkError::Storage(StorageError::NodeNotFound { .. })) => {
            return Err(not_a_card());
        }
        Err(e) => return Err(e.into()),
    };
    let files = attachment_save::probe(work, settings, request.attachments).await?;
    let key = request.key;
    let comment = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: key.clone(),
                author: author.clone(),
                body: request.text,
            },
            &[(WorkEdgeKind::On, card.id.clone())],
        )
        .await
        .map_err(|e| already_saved("comment", &key, e))?;
    let attached = attach_all(work, settings, author, &comment, files).await?;
    Ok(CardWriteOutcome {
        node_id: comment.id.as_str().to_owned(),
        card_id: card.id.as_str().to_owned(),
        attached,
    })
}

fn already_saved(what: &'static str, key: &str, e: WorkError) -> CardWriteError {
    match e {
        WorkError::AlreadyExists { .. } => CardWriteError::AlreadySaved {
            what,
            key: key.to_owned(),
        },
        other => other.into(),
    }
}

/// Attaches every checked file to `to`, as `author`, and records each as
/// trusted. Answers how many were attached.
async fn attach_all(
    work: &WorkGraph,
    settings: &SettingsDb,
    author: &Author,
    to: &WorkNode,
    files: Vec<AttachmentFile>,
) -> Result<usize, CardWriteError> {
    let count = files.len();
    for file in files {
        let node = work.attach(&to.id, author.clone(), file).await?;
        trust_own_file(settings, file_of(&node)?).await?;
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use hylla_storage_sqlite::SqliteStorage;

    use super::*;
    use crate::work_board::{attachment_trust, kanban_card};

    async fn work() -> WorkGraph {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        WorkGraph::from_storage(std::sync::Arc::new(storage))
            .await
            .expect("schema")
    }

    /// A board with two declared columns and the shipped attachment limit.
    async fn settings() -> SettingsDb {
        let db = SettingsDb::open_in_memory().await.expect("settings");
        db.seed_default_attachment_limits().await.expect("limits");
        db.vocab_column_declare("todo", 1000).await.expect("todo");
        db.vocab_column_declare("done", 1010).await.expect("done");
        db
    }

    fn person() -> Author {
        Author::new("developer").expect("author")
    }

    fn file(dir: &Path, name: &str, bytes: &[u8]) -> String {
        let path: PathBuf = std::fs::canonicalize(dir).expect("real").join(name);
        std::fs::write(&path, bytes).expect("file");
        path.display().to_string()
    }

    async fn a_column(settings: &SettingsDb) -> String {
        declared_columns(settings)
            .await
            .expect("columns")
            .first()
            .expect("a declared column")
            .name
            .clone()
    }

    fn create(key: &str, title: &str, column: &str, files: Vec<String>) -> CardCreateRequest {
        CardCreateRequest {
            key: key.to_owned(),
            title: title.to_owned(),
            body: "Details here".to_owned(),
            column: column.to_owned(),
            attachments: files,
        }
    }

    /// A new card lands in its column with its files on the card itself, each
    /// with the time it was added and the folder it is in, and each trusted.
    #[tokio::test]
    async fn a_new_card_carries_the_files_it_was_made_with() {
        let (work, settings) = (work().await, settings().await);
        let dir = tempfile::tempdir().expect("dir");
        let shot = file(dir.path(), "shot.png", b"\x89PNG\r\n\x1a\nnew-card");
        let column = a_column(&settings).await;

        let made = card_create(
            &work,
            &settings,
            &person(),
            create("k-1", "Fix the login", &column, vec![shot.clone()]),
        )
        .await
        .expect("created");
        assert_eq!(made.attached, 1);

        let read = kanban_card(&work, &made.card_id).await.expect("read");
        let card = read.free_card.expect("a board card");
        assert_eq!(
            (
                card.title.as_str(),
                card.body.as_str(),
                card.column.as_str()
            ),
            ("Fix the login", "Details here", column.as_str())
        );
        assert_eq!(card.attachments.len(), 1);
        let a = &card.attachments[0];
        assert_eq!(a.file_name, "shot.png");
        assert_eq!(a.author, "developer");
        assert!(a.added_at.is_some(), "the time it was added is recorded");
        assert_eq!(
            a.folder,
            Path::new(&shot)
                .parent()
                .expect("folder")
                .display()
                .to_string()
        );
        let trust = attachment_trust(&work, &settings, &a.attachment_id)
            .await
            .expect("trust");
        assert_eq!(trust.state, "trusted", "a file the person added is trusted");
    }

    /// A comment's files hang on the comment, not on the card, so the card
    /// shows them with the words they came with.
    #[tokio::test]
    async fn a_comments_files_are_tied_to_the_comment() {
        let (work, settings) = (work().await, settings().await);
        let dir = tempfile::tempdir().expect("dir");
        let notes = file(dir.path(), "notes.txt", b"what I saw");
        let column = a_column(&settings).await;
        let card = card_create(
            &work,
            &settings,
            &person(),
            create("k-2", "Bug", &column, vec![]),
        )
        .await
        .expect("card");

        let said = card_comment(
            &work,
            &settings,
            &person(),
            CardCommentRequest {
                card_id: card.card_id.clone(),
                key: "c-1".to_owned(),
                text: "Here is what I saw".to_owned(),
                attachments: vec![notes.clone()],
            },
        )
        .await
        .expect("commented");
        assert_eq!(
            (said.card_id.as_str(), said.attached),
            (card.card_id.as_str(), 1)
        );

        let read = kanban_card(&work, &card.card_id)
            .await
            .expect("read")
            .free_card
            .expect("board card");
        assert!(
            read.attachments.is_empty(),
            "nothing hangs on the card itself"
        );
        assert_eq!(read.comments.len(), 1);
        let comment = &read.comments[0];
        assert_eq!(comment.id, said.node_id);
        assert_eq!(comment.body, "Here is what I saw");
        assert_eq!(comment.author, "developer");
        assert_eq!(comment.attachments.len(), 1);
        let a = &comment.attachments[0];
        assert_eq!(a.file_name, "notes.txt");
        assert_eq!(
            a.folder,
            Path::new(&notes)
                .parent()
                .expect("folder")
                .display()
                .to_string()
        );
        assert!(a.added_at.is_some());
    }

    /// Every refusal comes before any write: a refused file, a blank title, an
    /// undeclared column, a blank comment and a card that is not there leave
    /// the board as it was. A key sent again is already saved, not a second
    /// card.
    #[tokio::test]
    async fn a_refused_write_leaves_nothing_behind() {
        let (work, settings) = (work().await, settings().await);
        let dir = tempfile::tempdir().expect("dir");
        let column = a_column(&settings).await;
        let missing = dir.path().join("gone.png").display().to_string();
        let shot = file(dir.path(), "shot.png", b"\x89PNG\r\n\x1a\nkept");

        let refused = card_create(
            &work,
            &settings,
            &person(),
            create(
                "k-3",
                "With a missing file",
                &column,
                vec![shot.clone(), missing],
            ),
        )
        .await
        .expect_err("a missing file");
        assert!(
            matches!(refused, CardWriteError::Attachment(_)),
            "{refused:?}"
        );
        assert!(
            kanban_card(&work, "hylla.work@main/card/k-3")
                .await
                .expect("read")
                .free_card
                .is_none(),
            "no card was written"
        );

        for (title, col) in [("  ", column.as_str()), ("Two\nlines", column.as_str())] {
            let e = card_create(
                &work,
                &settings,
                &person(),
                create("k-4", title, col, vec![]),
            )
            .await
            .expect_err("a refused title");
            assert!(matches!(e, CardWriteError::Work(_)), "{e:?}");
        }
        let e = card_create(
            &work,
            &settings,
            &person(),
            create("k-4", "Fine", "nowhere", vec![]),
        )
        .await
        .expect_err("an undeclared column");
        assert!(
            matches!(e, CardWriteError::UndeclaredColumn { .. }),
            "{e:?}"
        );
        assert!(
            kanban_card(&work, "hylla.work@main/card/k-4")
                .await
                .expect("read")
                .free_card
                .is_none()
        );

        let card = card_create(
            &work,
            &settings,
            &person(),
            create("k-5", "Once", &column, vec![]),
        )
        .await
        .expect("card");
        let again = card_create(
            &work,
            &settings,
            &person(),
            create("k-5", "Once", &column, vec![]),
        )
        .await
        .expect_err("the same key again");
        assert!(
            matches!(again, CardWriteError::AlreadySaved { what: "card", .. }),
            "{again:?}"
        );

        let comment = |card_id: &str, text: &str, files: Vec<String>| CardCommentRequest {
            card_id: card_id.to_owned(),
            key: "c-2".to_owned(),
            text: text.to_owned(),
            attachments: files,
        };
        let e = card_comment(
            &work,
            &settings,
            &person(),
            comment(&card.card_id, " \n", vec![]),
        )
        .await
        .expect_err("blank");
        assert!(matches!(e, CardWriteError::BlankText), "{e:?}");
        let e = card_comment(
            &work,
            &settings,
            &person(),
            comment("hylla.work@main/card/never", "hello", vec![]),
        )
        .await
        .expect_err("no such card");
        assert!(matches!(e, CardWriteError::NotACard { .. }), "{e:?}");
        let e = card_comment(
            &work,
            &settings,
            &person(),
            comment(
                &card.card_id,
                "hello",
                vec![dir.path().join("nope").display().to_string()],
            ),
        )
        .await
        .expect_err("a missing file");
        assert!(matches!(e, CardWriteError::Attachment(_)), "{e:?}");
        let read = kanban_card(&work, &card.card_id)
            .await
            .expect("read")
            .free_card
            .expect("card");
        assert!(read.comments.is_empty(), "no comment was written");
        assert!(read.attachments.is_empty());
        assert_eq!(
            std::fs::read(&shot).expect("untouched"),
            b"\x89PNG\r\n\x1a\nkept"
        );
    }

    /// Each refusal reads as one short sentence the person can act on.
    #[test]
    fn refusals_are_said_in_plain_words() {
        let cases = [
            (CardWriteError::BlankText, "Write something first."),
            (
                CardWriteError::Work(WorkError::EmptyTitle),
                "Give the card a title.",
            ),
            (
                CardWriteError::UndeclaredColumn {
                    column: "x".to_owned(),
                },
                "That column is not on this board. Pick another.",
            ),
            (
                CardWriteError::AlreadySaved {
                    what: "card",
                    key: "k".to_owned(),
                },
                "This was already saved. Check the board before sending it again.",
            ),
        ];
        for (e, said) in cases {
            assert_eq!(card_write_refusal(&e).error, said);
        }
    }
}
