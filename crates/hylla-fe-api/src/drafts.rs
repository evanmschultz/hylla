//! The person's comment and answer drafts on the board (DL-738), for the
//! desktop and, over the link, the phone and the iPad: read one, save one
//! over the version the device read, remove one once sent.
//!
//! Only the person's own surfaces call these; no agent tool does. A save
//! another device overtook comes back as
//! [`DraftSaveOutcome::Stale`](crate::drafts::DraftSaveOutcome::Stale) with
//! the draft as it is now, an answer rather than an error, so the device
//! keeps its own text and shows both.

use hylla_work::{
    Draft, DraftError, DraftLines, DraftLink, DraftLinkTarget, DraftTarget, DraftText, WorkError,
    WorkGraph, WorkLimits,
};
use serde::{Deserialize, Serialize};

use crate::dto::{LinkLines, LinkRequest, LinkRequestTarget};

/// Which draft: the comment on a card, or the answer to one of its questions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DraftTargetRequest {
    /// Work-graph id of the card.
    pub card_id: String,
    /// Work-graph id of the question the answer answers; absent for a
    /// comment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_id: Option<String>,
}

/// The person saves what they have written so far.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DraftSaveRequest {
    /// Which draft.
    #[serde(flatten)]
    pub target: DraftTargetRequest,
    /// The text, as typed.
    pub text: String,
    /// Whom they picked so far; may be no one.
    #[serde(default)]
    pub to: Vec<String>,
    /// The links picked into the text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<LinkRequest>,
    /// The version this device last read or saved; absent when it holds
    /// none. A save over a version another device wrote since is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
}

/// The person's draft was sent or thrown away.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DraftClearRequest {
    /// Which draft.
    #[serde(flatten)]
    pub target: DraftTargetRequest,
    /// The version this device last read or saved: a newer one another
    /// device saved is kept.
    pub base: String,
}

/// One draft as the person's devices read it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KanbanDraft {
    /// Work-graph id of the card.
    pub card_id: String,
    /// The question an answer draft answers; absent for a comment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_id: Option<String>,
    /// The text, as typed.
    pub text: String,
    /// Whom they picked; may be no one.
    pub to: Vec<String>,
    /// The links picked into the text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<LinkRequest>,
    /// This version: the next save names it.
    pub version: String,
    /// When it was saved, RFC 3339 in UTC.
    pub at: String,
}

/// What a save did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case", deny_unknown_fields)]
pub enum DraftSaveOutcome {
    /// Saved; this is the draft now.
    Saved {
        /// The draft as saved.
        draft: KanbanDraft,
    },
    /// Another device saved or removed the draft since this one read it.
    /// Nothing was written; this device keeps its text.
    Stale {
        /// The draft as it is now; absent once it was removed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        current: Option<KanbanDraft>,
    },
    /// The card was deleted, and its drafts with it. Nothing was written,
    /// and no later save can land: the device stops trying and keeps its
    /// text.
    Gone,
    /// The card is archived. Nothing was written until the person
    /// unarchives it; the device keeps its text and shows `message`.
    Archived {
        /// What the person reads.
        message: String,
    },
}

/// What a removal did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case", deny_unknown_fields)]
pub enum DraftClearOutcome {
    /// Gone, or gone already.
    Cleared,
    /// Another device saved newer text since, which stays.
    Stale {
        /// The draft as it is now.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        current: Option<KanbanDraft>,
    },
}

/// A draft call refused or failed.
#[derive(Debug, thiserror::Error)]
pub enum DraftApiError {
    /// An id that names no card or question, a question not on the card, or
    /// a name a reader could not tell apart: the caller's to put right.
    /// Nothing was written.
    #[error("{0}")]
    Refused(String),
    /// Reading or writing `work.db` failed.
    #[error(transparent)]
    Work(WorkError),
}

impl DraftApiError {
    /// The error as every host sends it: its words, and `"draft_refused":
    /// true` when the board read the request and refused it. A device stops
    /// trying again on a refusal, which no retry can change, and says why;
    /// it branches on the field, never on the words.
    #[must_use]
    pub fn wire_body(&self) -> serde_json::Value {
        match self {
            Self::Refused(_) => serde_json::json!({
                "error": self.to_string(),
                "draft_refused": true,
            }),
            Self::Work(_) => serde_json::json!({ "error": self.to_string() }),
        }
    }
}

impl From<WorkError> for DraftApiError {
    fn from(e: WorkError) -> Self {
        match e {
            refused @ (WorkError::BadDraft { .. }
            | WorkError::WrongKind { .. }
            | WorkError::NotABoardCard { .. }
            | WorkError::TooLong { .. }
            | WorkError::BadRecipient { .. }
            | WorkError::Link(_)) => Self::Refused(refused.to_string()),
            WorkError::Storage(hylla_storage::StorageError::NodeNotFound { id, .. }) => {
                Self::Refused(format!("{id} is not on the board"))
            }
            other => Self::Work(other),
        }
    }
}

fn target_of(request: &DraftTargetRequest) -> Result<DraftTarget, DraftApiError> {
    let id = |raw: &str| {
        crate::parse_node_id(raw).map_err(|e| DraftApiError::Refused(format!("{raw}: {e}")))
    };
    let card = id(&request.card_id)?;
    Ok(match &request.question_id {
        None => DraftTarget::Comment { card },
        Some(question) => DraftTarget::Answer {
            card,
            question: id(question)?,
        },
    })
}

fn version_of(raw: &str) -> Result<hylla_work::DraftVersion, DraftApiError> {
    Ok(hylla_work::draft_version(raw)?)
}

fn link_in(link: LinkRequest) -> DraftLink {
    DraftLink {
        key: link.key,
        target: match link.target {
            LinkRequestTarget::Card { id } => DraftLinkTarget::Card { id },
            LinkRequestTarget::Comment { id } => DraftLinkTarget::Comment { id },
            LinkRequestTarget::File {
                path,
                lines,
                branch,
            } => DraftLinkTarget::File {
                path,
                lines: lines.map(|l| DraftLines {
                    start: l.start,
                    end: l.end,
                }),
                branch,
            },
            LinkRequestTarget::Person { name, id } => DraftLinkTarget::Person { name, id },
        },
    }
}

fn link_out(link: DraftLink) -> LinkRequest {
    LinkRequest {
        key: link.key,
        target: match link.target {
            DraftLinkTarget::Card { id } => LinkRequestTarget::Card { id },
            DraftLinkTarget::Comment { id } => LinkRequestTarget::Comment { id },
            DraftLinkTarget::File {
                path,
                lines,
                branch,
            } => LinkRequestTarget::File {
                path,
                lines: lines.map(|l| LinkLines {
                    start: l.start,
                    end: l.end,
                }),
                branch,
            },
            DraftLinkTarget::Person { name, id } => LinkRequestTarget::Person { name, id },
        },
    }
}

fn shown(draft: Draft) -> KanbanDraft {
    KanbanDraft {
        card_id: draft.target.card().as_str().to_owned(),
        question_id: draft.target.question().map(|q| q.as_str().to_owned()),
        text: draft.content.text,
        to: draft.content.to,
        links: draft.content.links.into_iter().map(link_out).collect(),
        version: draft.version.to_string(),
        at: draft.at,
    }
}

/// The person's draft the request names, or `None` when there is none.
///
/// # Errors
/// [`DraftApiError::Refused`] for an id that is none; storage failure.
pub async fn kanban_draft_get(
    work: &WorkGraph,
    request: &DraftTargetRequest,
) -> Result<Option<KanbanDraft>, DraftApiError> {
    Ok(work.draft(&target_of(request)?).await?.map(shown))
}

/// Saves the person's draft over the version the device read; a card
/// deleted since is answered [`DraftSaveOutcome::Gone`], an archived one
/// [`DraftSaveOutcome::Archived`]. A draft holds text of any length: what the
/// person writes is never cut, and their send carries no length limit, so
/// neither may the copy that keeps it safe until then.
///
/// # Errors
/// [`DraftApiError::Refused`] for a target that is no card, a question not
/// on it, or a bad name; storage failure.
pub async fn kanban_draft_save(
    work: &WorkGraph,
    limits: &WorkLimits,
    request: DraftSaveRequest,
) -> Result<DraftSaveOutcome, DraftApiError> {
    let target = target_of(&request.target)?;
    let base = request.base.as_deref().map(version_of).transpose()?;
    let content = DraftText {
        text: request.text,
        to: request.to,
        links: request.links.into_iter().map(link_in).collect(),
    };
    let person = limits.without_body_limit();
    match work.draft_save(&target, content, base, &person).await {
        Ok(draft) => Ok(DraftSaveOutcome::Saved {
            draft: shown(draft),
        }),
        Err(DraftError::Stale { current }) => Ok(DraftSaveOutcome::Stale {
            current: current.map(|d| shown(*d)),
        }),
        Err(DraftError::Gone) => Ok(DraftSaveOutcome::Gone),
        Err(archived @ DraftError::Archived) => Ok(DraftSaveOutcome::Archived {
            message: archived.to_string(),
        }),
        Err(DraftError::Work(e)) => Err(e.into()),
    }
}

/// Removes the person's draft, as the device last read it.
///
/// # Errors
/// [`DraftApiError::Refused`] for an id or version that is none; storage
/// failure.
pub async fn kanban_draft_clear(
    work: &WorkGraph,
    request: &DraftClearRequest,
) -> Result<DraftClearOutcome, DraftApiError> {
    let target = target_of(&request.target)?;
    match work.draft_clear(&target, version_of(&request.base)?).await {
        Ok(()) => Ok(DraftClearOutcome::Cleared),
        Err(DraftError::Stale { current }) => Ok(DraftClearOutcome::Stale {
            current: current.map(|d| shown(*d)),
        }),
        // A card deleted took its drafts with it: nothing is left to remove.
        Err(DraftError::Gone) => Ok(DraftClearOutcome::Cleared),
        // A removal never loses words, so no archive refuses one; said
        // whole should one ever come.
        Err(archived @ DraftError::Archived) => Err(DraftApiError::Refused(archived.to_string())),
        Err(DraftError::Work(e)) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn work() -> WorkGraph {
        let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory()
            .await
            .expect("open");
        WorkGraph::from_storage(std::sync::Arc::new(storage))
            .await
            .expect("schema")
    }

    fn limits() -> WorkLimits {
        let mut cascade = hylla_config::Cascade::new();
        cascade.push(
            hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML)
                .expect("limits definition"),
        );
        WorkLimits::resolve(&cascade).expect("limits")
    }

    async fn card(work: &WorkGraph) -> String {
        work.create_card(
            hylla_work::NewCard {
                key: "plan".into(),
                author: hylla_work::Author::new("planner").expect("author"),
                title: "Plan".into(),
                column: "todo".into(),
                body: String::new(),
                to: Vec::new(),
            },
            &hylla_work::DeclaredColumns::new(["todo"]).expect("columns"),
        )
        .await
        .expect("card")
        .id
        .to_string()
    }

    fn save(card: &str, text: &str, base: Option<&str>) -> DraftSaveRequest {
        DraftSaveRequest {
            target: DraftTargetRequest {
                card_id: card.to_owned(),
                question_id: None,
            },
            text: text.to_owned(),
            to: Vec::new(),
            links: vec![LinkRequest {
                key: "f".into(),
                target: LinkRequestTarget::File {
                    path: "/abs/notes.md".into(),
                    lines: Some(LinkLines { start: 2, end: 4 }),
                    branch: None,
                },
            }],
            base: base.map(str::to_owned),
        }
    }

    /// Saved with no one picked and read back whole, links included; a save
    /// over a version another device replaced is answered stale with that
    /// device's draft, on the wire as the devices read it.
    #[tokio::test]
    async fn a_stale_save_is_answered_with_the_draft_as_it_is_now() {
        let work = work().await;
        let limits = limits();
        let card = card(&work).await;
        let DraftSaveOutcome::Saved { draft: first } =
            kanban_draft_save(&work, &limits, save(&card, "first", None))
                .await
                .expect("saved")
        else {
            panic!("not saved");
        };
        assert!(first.to.is_empty());
        let read = kanban_draft_get(
            &work,
            &DraftTargetRequest {
                card_id: card.clone(),
                question_id: None,
            },
        )
        .await
        .expect("read")
        .expect("kept");
        assert_eq!(read, first);
        assert_eq!(read.links, save(&card, "", None).links);
        kanban_draft_save(
            &work,
            &limits,
            save(&card, "the Mac's", Some(&first.version)),
        )
        .await
        .expect("saved over the first");
        let stale = kanban_draft_save(
            &work,
            &limits,
            save(&card, "the phone's", Some(&first.version)),
        )
        .await
        .expect("answered");
        let wire = serde_json::to_value(&stale).expect("wire");
        assert_eq!(wire["outcome"], "stale", "{wire}");
        assert_eq!(wire["current"]["text"], "the Mac's", "{wire}");
        let cleared = kanban_draft_clear(
            &work,
            &DraftClearRequest {
                target: DraftTargetRequest {
                    card_id: card.clone(),
                    question_id: None,
                },
                base: first.version.clone(),
            },
        )
        .await
        .expect("answered");
        assert!(
            matches!(&cleared, DraftClearOutcome::Stale { current: Some(c) } if c.text == "the Mac's"),
            "{cleared:?}"
        );
    }

    /// A save for a card deleted since is answered `gone`, so the device
    /// stops trying and says so; removing its draft then is passed over.
    #[tokio::test]
    async fn a_save_on_a_deleted_card_is_answered_gone() {
        let work = work().await;
        let limits = limits();
        let card = card(&work).await;
        let DraftSaveOutcome::Saved { draft: first } =
            kanban_draft_save(&work, &limits, save(&card, "first", None))
                .await
                .expect("saved")
        else {
            panic!("not saved");
        };
        let id = crate::parse_node_id(&card).expect("id");
        let node = work.node(&id).await.expect("read card");
        work.delete_card(&node).await.expect("deleted");
        for base in [Some(first.version.as_str()), None] {
            let gone = kanban_draft_save(&work, &limits, save(&card, "more", base))
                .await
                .expect("answered");
            let wire = serde_json::to_value(&gone).expect("wire");
            assert_eq!(wire, serde_json::json!({"outcome": "gone"}), "{base:?}");
        }
        let cleared = kanban_draft_clear(
            &work,
            &DraftClearRequest {
                target: DraftTargetRequest {
                    card_id: card.clone(),
                    question_id: None,
                },
                base: first.version,
            },
        )
        .await
        .expect("answered");
        assert_eq!(cleared, DraftClearOutcome::Cleared);
    }

    /// A save for an archived card is answered `archived` with the words the
    /// person reads, and writes nothing; once unarchived, it saves.
    #[tokio::test]
    async fn a_save_on_an_archived_card_is_answered_archived() {
        let work = work().await;
        let limits = limits();
        let card = card(&work).await;
        let id = crate::parse_node_id(&card).expect("id");
        let node = work.node(&id).await.expect("read card");
        let archived = work
            .archive_card(&node, hylla_work::Author::new("developer").expect("author"))
            .await
            .expect("archived");
        let refused = kanban_draft_save(&work, &limits, save(&card, "kept here", None))
            .await
            .expect("answered");
        let wire = serde_json::to_value(&refused).expect("wire");
        assert_eq!(
            wire,
            serde_json::json!({
                "outcome": "archived",
                "message": "This card is archived. Unarchive it to keep writing.",
            }),
        );
        let target = DraftTargetRequest {
            card_id: card.clone(),
            question_id: None,
        };
        assert_eq!(kanban_draft_get(&work, &target).await.expect("read"), None);
        work.unarchive_card(
            &archived,
            hylla_work::Author::new("developer").expect("author"),
        )
        .await
        .expect("unarchived");
        let saved = kanban_draft_save(&work, &limits, save(&card, "kept here", None))
            .await
            .expect("answered");
        assert!(matches!(saved, DraftSaveOutcome::Saved { .. }), "{saved:?}");
    }

    /// A draft far over the declared body limit saves and reads back whole:
    /// what the person writes is never cut, and their send has no limit, so
    /// the copy that keeps it until then has none either.
    #[tokio::test]
    async fn a_draft_over_the_body_limit_saves_and_reads_back_whole() {
        let work = work().await;
        let limits = limits();
        let card = card(&work).await;
        let long = "x".repeat(60_000);
        assert!(long.chars().count() > limits.body_max_chars());
        let saved = kanban_draft_save(&work, &limits, save(&card, &long, None))
            .await
            .expect("a long draft is not refused");
        assert!(matches!(saved, DraftSaveOutcome::Saved { .. }), "{saved:?}");
        let read = kanban_draft_get(
            &work,
            &DraftTargetRequest {
                card_id: card.clone(),
                question_id: None,
            },
        )
        .await
        .expect("read")
        .expect("kept");
        assert_eq!(read.text.chars().count(), 60_000);
        assert_eq!(read.text, long);
    }

    /// A target that is no card, a question not on the card, or a version
    /// that is none is the caller's to put right, and writes nothing.
    #[tokio::test]
    async fn a_bad_target_is_refused() {
        let work = work().await;
        let limits = limits();
        let card = card(&work).await;
        let mut on_question = save(&card, "x", None);
        on_question.target.question_id = Some("hylla.work@main/question/none".into());
        for (request, what) in [
            (save("hylla.work@main/card/none", "x", None), "no card"),
            (on_question, "no question"),
            (save(&card, "x", Some("not-a-version")), "no version"),
        ] {
            let refused = kanban_draft_save(&work, &limits, request)
                .await
                .expect_err(what);
            assert!(
                matches!(refused, DraftApiError::Refused(_)),
                "{what}: {refused:?}"
            );
        }
        assert!(
            work.nodes_of(hylla_work::WorkNodeKind::Draft)
                .await
                .expect("drafts")
                .is_empty()
        );
    }
}
