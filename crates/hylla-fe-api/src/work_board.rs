//! The kanban board as a read of the work graph (DL-336) with columns from the
//! declared vocabulary (DL-312).
//!
//! Nothing here names a column: the declaration supplies them in order, and a
//! card whose column the declaration lacks is returned as-is so the viewer can
//! fail loud on it instead of the read hiding it.

use std::collections::{BTreeMap, BTreeSet};

#[cfg(feature = "card-answer")]
use hylla_model::{ArtifactRef, Scope};
use hylla_model::{ModelError, NodeId, Snapshot};
use hylla_settings::{FileTrust, SettingsDb, SettingsError, TrustDecision};
use hylla_storage::StorageError;
use hylla_work::{
    Author, Sight, Subject, WorkEdgeKind, WorkError, WorkGraph, WorkHead, WorkNode, WorkNodeKind,
    WorkNodeVersion,
};

use crate::dto::{
    CardChangeOutcome, CardDeleteOutcome, CardMoveOutcome, KanbanAttachment, KanbanAttachmentPin,
    KanbanBoard, KanbanBoardMark, KanbanCard, KanbanCardRead, KanbanColumn, KanbanCopyOf,
    KanbanEntry, KanbanFreeCard, KanbanQuestion, KanbanReceipt, KanbanRun, KanbanTag,
};
use hylla_work::BoardOrder;
use hylla_work::settings_request::{DecidedAhead, DecisionsAhead};

/// The scope `hylla-work` writes every node under. Restated because the crate
/// keeps it private; a mismatch fails the step lookup an answer makes, which
/// the card-answer suite refutes.
#[cfg(any(test, feature = "card-answer"))]
const WORK_ARTIFACT_ID: &str = "hylla.work";
#[cfg(any(test, feature = "card-answer"))]
const WORK_BRANCH: &str = "main";

/// Why the board could not be read. Every refusal names the row it refused.
#[derive(Debug, thiserror::Error)]
pub enum KanbanBoardError {
    /// A work row does not have the shape the runtime projection writes.
    #[error("work row {id} is not a well-formed board row: {reason}")]
    Corrupt {
        /// Offending row.
        id: String,
        /// What was wrong.
        reason: String,
    },
    /// Reading the declared column vocabulary failed.
    #[error(transparent)]
    Settings(#[from] SettingsError),
    /// No attachment size limit is declared, so no file can be sized before
    /// it is read.
    #[error(
        "No attachment size limit is set, so Hylla cannot check this file's size before reading it. Set \"{}\" in Settings.",
        hylla_settings::ATTACHMENT_LIMIT_NAME
    )]
    AttachmentLimitsUndeclared,
    /// The owner has not said this file may be opened, so its bytes are not
    /// read. Carries what the prompt shows.
    #[error("{} is not trusted to be opened ({})", .0.file_name, .0.state)]
    AttachmentUntrusted(Box<AttachmentTrust>),
    /// The id asked for is not a card's.
    #[error("{id:?} is not a card")]
    NotACard {
        /// The id as given.
        id: String,
    },
    /// A page of the Archived lane was asked for from a place no page named.
    #[error("{cursor:?} is not where a page of the Archived lane starts")]
    BadCursor {
        /// The cursor as given.
        cursor: String,
    },
    /// Changes were asked for since a write no `work.db` can have made.
    #[error("{since} is not a write of work.db; ask with 0 or an `at` this desktop gave")]
    BadSince {
        /// The `since` as given.
        since: i64,
    },
    /// No `board.sync` row says how a board view keeps up, so none is guessed.
    #[error(
        "No board sync setting (`board.sync`) is declared, so Hylla will not guess how often a board view checks for changes or how large an Archived lane page is. Restart Hylla to seed it, or declare it."
    )]
    BoardSyncUndeclared,
    /// The detail changed while its independently pinned pieces were read.
    #[error("card {id} changed while it was read; request its detail again")]
    DetailChanged { id: String },
    /// Work-graph failure.
    #[error(transparent)]
    Work(#[from] WorkError),
    /// Storage failure.
    #[error(transparent)]
    Storage(#[from] StorageError),
    /// Scope construction failure.
    #[error(transparent)]
    Model(#[from] ModelError),
}

fn corrupt(id: &NodeId, reason: impl Into<String>) -> KanbanBoardError {
    KanbanBoardError::Corrupt {
        id: id.as_str().to_owned(),
        reason: reason.into(),
    }
}

/// Inverse of the projection's key escaping. An escape it did not write is
/// corruption, never passed through.
fn unescape(id: &NodeId, raw: &str) -> Result<String, KanbanBoardError> {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(at) = rest.find('%') {
        out.push_str(&rest[..at]);
        let code = rest.get(at + 1..at + 3);
        out.push(match code {
            Some("25") => '%',
            Some("2F") => '/',
            Some("3A") => ':',
            _ => return Err(corrupt(id, format!("unknown escape in key {raw:?}"))),
        });
        rest = &rest[at + 3..];
    }
    out.push_str(rest);
    Ok(out)
}

/// Everything hanging on a card: its comments, questions with their answers, and outcomes.
struct CardThread {
    comments: Vec<KanbanEntry>,
    questions: Vec<KanbanQuestion>,
    outcomes: Vec<KanbanEntry>,
    /// The latest comment sent as an escalation; `None` when none was.
    escalated: Option<Snapshot>,
}

impl CardThread {
    /// The write that put the card on top: when it was made, or when it was
    /// last escalated.
    fn topped(&self, created: Snapshot) -> i64 {
        write_number(self.escalated.map_or(created, |at| at.max(created)))
    }

    /// The comment `node`, read at `at`, counted toward when the card was
    /// topped when it is an escalation.
    fn comment(&mut self, node: &WorkNode, at: Snapshot) {
        if node.escalated {
            self.escalated = self.escalated.max(Some(at));
        }
    }
}

/// The `work.db` write a snapshot belongs to. The work graph writes only
/// committed snapshots, one band per write, so the band counts writes; the
/// packed value would not fit a JavaScript number once the count grows.
pub(crate) fn write_number(at: Snapshot) -> i64 {
    at.value() / Snapshot::SCALE
}

/// `node` as the board shows it; `original` is the file it is a marked copy
/// of, if it is one.
pub(crate) fn attachment_of(
    node: &WorkNode,
    original: Option<&WorkNode>,
) -> Result<KanbanAttachment, KanbanBoardError> {
    let file = node
        .attachment
        .as_ref()
        .ok_or_else(|| corrupt(&node.id, "attachment node carries no file"))?;
    let copy_of = original
        .map(|o| {
            let of = o
                .attachment
                .as_ref()
                .ok_or_else(|| corrupt(&node.id, "a copy_of edge points at a node with no file"))?;
            Ok::<_, KanbanBoardError>(KanbanCopyOf {
                attachment_id: o.id.as_str().to_owned(),
                file_name: of.file_name().to_owned(),
            })
        })
        .transpose()?;
    Ok(KanbanAttachment {
        attachment_id: node.id.as_str().to_owned(),
        file_name: file.file_name().to_owned(),
        size: file.size(),
        sha256: file.sha256().to_owned(),
        media_type: file.media_type().to_owned(),
        author: node.author.as_str().to_owned(),
        added_at: file.added_at().map(str::to_owned),
        folder: file.folder().to_owned(),
        copy_of,
        pin: pin_of(file),
    })
}

/// The pin `file` carries, as the board shows it.
fn pin_of(file: &hylla_work::AttachmentFile) -> Option<KanbanAttachmentPin> {
    Some(match file.pinned()? {
        hylla_work::LinkPin::Git { commit, branch, .. } => KanbanAttachmentPin::Commit {
            commit: commit.clone(),
            branch: branch.clone(),
        },
        hylla_work::LinkPin::Content { .. } => KanbanAttachmentPin::Content,
    })
}

/// The attachment `node` as the board shows it, its original read by id.
pub(crate) async fn attachment_read_back(
    work: &WorkGraph,
    node: &WorkNode,
) -> Result<KanbanAttachment, KanbanBoardError> {
    let original = match work.copy_of(&node.id).await? {
        Some(id) => Some(work.attachment(&id).await?),
        None => None,
    };
    attachment_of(node, original.as_ref())
}

fn attachments(head: &WorkHead, on: &NodeId) -> Result<Vec<KanbanAttachment>, KanbanBoardError> {
    head.attachments_of(on)?
        .iter()
        .map(|node| attachment_of(node, head.copy_of(&node.id)?.as_ref()))
        .collect()
}

/// Which thread item `id` names, from the id alone: the board may not show
/// it, and a screen must still say what it was.
fn linked_entry(id: &NodeId) -> Option<crate::dto::KanbanLinkedEntry> {
    use crate::dto::KanbanLinkedEntry as E;
    match WorkNodeKind::of_id(id)? {
        WorkNodeKind::Comment => Some(E::Comment),
        WorkNodeKind::Question => Some(E::Question),
        WorkNodeKind::Answer => Some(E::Answer),
        WorkNodeKind::Outcome => Some(E::Outcome),
        _ => None,
    }
}

/// An item's links as the board shows them to the reader `seen` answers for:
/// each target passes it before anything of the target is said, and one the
/// reader may not see shows only that a link is there (DL-691 items 2-3).
///
/// # Errors
/// What `seen` fails with.
pub(crate) fn kanban_links(
    links: Vec<hylla_work::Link>,
    seen: impl Fn(Subject<'_>) -> Result<bool, WorkError>,
) -> Result<Vec<crate::dto::KanbanLink>, WorkError> {
    use crate::dto::{KanbanLink, KanbanLinkTarget, LinkLines};
    use hylla_work::LinkTarget as T;
    links
        .into_iter()
        .map(|link| {
            let subject = match &link.target {
                T::Card { id } => Subject::Card(id),
                T::Comment { id, .. } => Subject::Entry(id),
                T::File { attachment, .. } => Subject::Attachment(attachment),
                T::Person { .. } => Subject::Person,
            };
            if !seen(subject)? {
                return Ok(KanbanLink {
                    key: link.key,
                    target: KanbanLinkTarget::Unseen,
                });
            }
            Ok(KanbanLink {
                key: link.key,
                target: match link.target {
                    T::Card { id } => KanbanLinkTarget::Card {
                        id: id.as_str().to_owned(),
                    },
                    T::Comment { id, card } => KanbanLinkTarget::Comment {
                        entry: linked_entry(&id),
                        id: id.as_str().to_owned(),
                        card_id: card.map(|c| c.as_str().to_owned()),
                    },
                    T::File { attachment, lines } => KanbanLinkTarget::File {
                        attachment_id: attachment.as_str().to_owned(),
                        lines: lines.map(|l| LinkLines {
                            start: l.start,
                            end: l.end,
                        }),
                    },
                    T::Person { id } => KanbanLinkTarget::Person {
                        id: id.to_string(),
                        name: None,
                    },
                },
            })
        })
        .collect()
}

/// [`kanban_links`] for the person's own read of `head`.
fn person_links(
    head: &WorkHead,
    links: Vec<hylla_work::Link>,
) -> Result<Vec<crate::dto::KanbanLink>, WorkError> {
    let sight = Sight::person();
    kanban_links(links, |subject| sight.sees(head, None, subject))
}

/// Names each person a link tags by the name the board knows them by now:
/// a link stores only the id, and a screen has no other way to say who.
fn name_tagged(links: &mut [crate::dto::KanbanLink], names: &hylla_settings::BoardNames) {
    for link in links {
        if let crate::dto::KanbanLinkTarget::Person { id, name } = &mut link.target {
            *name = names.name_of_id(id).map(str::to_owned);
        }
    }
}

/// [`name_tagged`] over a thread: its comments, questions, replies and
/// outcomes.
fn name_tagged_thread(
    comments: &mut [KanbanEntry],
    questions: &mut [KanbanQuestion],
    outcomes: &mut [KanbanEntry],
    names: &hylla_settings::BoardNames,
) {
    for entry in comments.iter_mut().chain(outcomes.iter_mut()) {
        name_tagged(&mut entry.links, names);
    }
    for question in questions {
        name_tagged(&mut question.links, names);
        for answer in &mut question.answers {
            name_tagged(&mut answer.links, names);
        }
    }
}

/// [`name_tagged`] over a card tied to no run and its thread.
pub(crate) fn name_tagged_free(card: &mut KanbanFreeCard, names: &hylla_settings::BoardNames) {
    name_tagged(&mut card.links, names);
    name_tagged_thread(
        &mut card.comments,
        &mut card.questions,
        &mut card.outcomes,
        names,
    );
}

/// [`name_tagged`] over a run step card's thread.
pub(crate) fn name_tagged_run(card: &mut KanbanCard, names: &hylla_settings::BoardNames) {
    name_tagged_thread(
        &mut card.comments,
        &mut card.questions,
        &mut card.outcomes,
        names,
    );
}

/// What a thread entry is, as the board names it (DL-582 item 1).
pub(crate) fn entry_kind(node: &WorkNode) -> &'static str {
    match node.kind {
        WorkNodeKind::Comment if node.change.is_some() => "board_change",
        WorkNodeKind::Comment if node.escalated => "escalation",
        WorkNodeKind::Comment => "comment",
        WorkNodeKind::Outcome => "outcome",
        WorkNodeKind::Answer => "answer",
        WorkNodeKind::Question => "question",
        other => other.as_str(),
    }
}

fn entry(head: &WorkHead, node: WorkNode) -> Result<KanbanEntry, KanbanBoardError> {
    let change = node
        .change
        .as_ref()
        .map(serde_json::to_value)
        .transpose()
        .map_err(|e| corrupt(&node.id, format!("board change: {e}")))?;
    // The person sees every card, so a re-parent line names each parent by
    // its title now (DL-684 item 3).
    let body = node.words(|id| head.line_name(id, true))?;
    Ok(KanbanEntry {
        attachments: attachments(head, &node.id)?,
        receipts: receipts(head, &node.id)?,
        receipts_unavailable: !head.current_metadata_available(),
        id: node.id.as_str().to_owned(),
        kind: entry_kind(&node).to_owned(),
        label: node.label,
        notify: node.notify,
        change,
        author: node.author.as_str().to_owned(),
        body,
        to: node.to,
        sent_at: node.sent_at,
        settings_decision: settings_decision(node.settings_approval.as_ref()),
        links: person_links(head, node.links)?,
    })
}

/// The decision an answer to a settings request records, as the board shows it.
pub(crate) fn settings_decision(
    approval: Option<&hylla_work::SettingsApproval>,
) -> Option<crate::dto::KanbanSettingsDecision> {
    match approval {
        Some(hylla_work::SettingsApproval::Decision {
            approved,
            comment,
            changed,
        }) => Some(crate::dto::KanbanSettingsDecision {
            approved: *approved,
            comment: comment.clone(),
            changed: *changed,
        }),
        _ => None,
    }
}

/// The settings change a question asks the person to approve, as the board
/// shows it: every setting from and to.
pub(crate) fn settings_request(
    approval: Option<&hylla_work::SettingsApproval>,
) -> Option<crate::dto::KanbanSettingsRequest> {
    match approval {
        Some(hylla_work::SettingsApproval::Request {
            reason,
            calls,
            shown,
            changes,
        }) => {
            // A shape row that cannot be read shows field by field, so the
            // person still sees all of it.
            let asks = hylla_settings::channel_shape_asks(changes).unwrap_or_default();
            let mut lines: Vec<crate::dto::KanbanSettingChange> = Vec::new();
            for s in shown {
                let Some(ask) = asks.iter().find(|ask| ask.setting() == s.setting) else {
                    let words = s.words();
                    lines.push(crate::dto::KanbanSettingChange {
                        setting: s.setting.clone(),
                        field: s.field.clone(),
                        from: s.from.clone(),
                        to: s.to.clone(),
                        words: crate::dto::KanbanSettingWords {
                            name: words.name,
                            place: words.place,
                            from: words.from,
                            to: words.to,
                            sentence: None,
                        },
                        asked_from: None,
                    });
                    continue;
                };
                if lines.iter().any(|line| line.setting == s.setting) {
                    continue;
                }
                let asked = ask.asked_words();
                lines.push(crate::dto::KanbanSettingChange {
                    setting: s.setting.clone(),
                    field: SHAPE_WHOLE_ROW.to_owned(),
                    from: None,
                    to: None,
                    words: crate::dto::KanbanSettingWords {
                        name: hylla_settings::setting_words(&s.setting).0,
                        place: None,
                        from: None,
                        sentence: Some(format!("Asked for: {asked}.")),
                        to: Some(asked),
                    },
                    asked_from: None,
                });
            }
            Some(crate::dto::KanbanSettingsRequest {
                reason: reason.clone(),
                tools: calls.iter().map(|c| c.tool.clone()).collect(),
                changes: lines,
                how_long: None,
            })
        }
        _ => None,
    }
}

/// The field a whole shape row is shown under: one setting to the person.
const SHAPE_WHOLE_ROW: &str = "value";

/// Each OPEN settings request among `questions` as it reads now: every
/// change's `from` is what the setting holds at this moment, and one that
/// changed after it was asked keeps what it held then in `asked_from`, so the
/// person sees it before choosing Approve. A decided request is left as it
/// was asked: that is its record.
///
/// # Errors
/// A question id that does not parse; a work or settings read failure.
pub(crate) async fn settings_requests_now(
    work: &WorkGraph,
    settings: &SettingsDb,
    questions: &mut [KanbanQuestion],
) -> Result<(), KanbanBoardError> {
    for question in questions {
        if question.error.is_some() {
            continue;
        }
        let Some(request) = question.settings_request.as_mut() else {
            continue;
        };
        if !question.answers.is_empty() {
            continue;
        }
        let id = crate::parse_node_id(&question.id).map_err(|e| KanbanBoardError::Corrupt {
            id: question.id.clone(),
            reason: e.to_string(),
        })?;
        let node = work.node(&id).await?;
        let Some(hylla_work::SettingsApproval::Request {
            changes,
            shown,
            calls,
            ..
        }) = &node.settings_approval
        else {
            continue;
        };
        let now = settings.shown_now(changes).await?;
        let asks = hylla_settings::channel_shape_asks(changes).unwrap_or_default();
        for change in &mut request.changes {
            if let Some(ask) = asks.iter().find(|ask| ask.setting() == change.setting) {
                let words = settings
                    .channel_shape_ask_words_now(
                        ask,
                        hylla_work::settings_request::asked_seconds(calls),
                    )
                    .await?;
                let moved = shown
                    .iter()
                    .filter(|asked| asked.setting == change.setting)
                    .any(|asked| {
                        now.iter().any(|line| {
                            line.setting == asked.setting
                                && line.field == asked.field
                                && line.from != asked.from
                        })
                    });
                if moved {
                    change.asked_from = Some(crate::dto::KanbanAskedFrom {
                        from: None,
                        words: None,
                    });
                }
                change.words.sentence = Some(words.sentence());
                change.words.from = Some(words.now);
                change.words.to = Some(words.would_be);
                // Another row of the same request may name no time, and the time
                // asked for still stands.
                if let Some(timed) = words.timed {
                    request.how_long = Some(crate::dto::KanbanHowLong {
                        session: timed.session,
                        length: timed.length,
                        until: timed.until,
                        returns_to: timed.returns_to,
                    });
                }
                continue;
            }
            let Some(line) = now
                .iter()
                .find(|n| n.setting == change.setting && n.field == change.field)
            else {
                continue;
            };
            if line.from == change.from {
                continue;
            }
            change.asked_from = Some(crate::dto::KanbanAskedFrom {
                from: change.from.take(),
                words: change.words.from.take(),
            });
            change.from = line.from.clone();
            change.words.from = line.words().from;
        }
    }
    Ok(())
}

/// [`kanban_card`] as the person reads it now: a request `settings.db` has
/// decided reads decided ([`BoardView::read_now`]), and an open settings
/// request on the card says what each setting holds at this moment
/// ([`settings_requests_now`]). Every screen that shows a card reads it so.
///
/// # Errors
/// As [`kanban_card`], or a settings read failure.
pub async fn kanban_card_now(
    work: &WorkGraph,
    settings: &SettingsDb,
    card_id: &str,
) -> Result<KanbanCardRead, KanbanBoardError> {
    let Some(view) = BoardView::read_card(work, card_id, Some(settings)).await? else {
        return Ok(KanbanCardRead {
            embedding_warnings: Vec::new(),
            card: None,
            free_card: None,
        });
    };
    let mut read = card_in(&view, card_id).await?;
    if read.card.is_some() || read.free_card.is_some() {
        let id = crate::parse_node_id(card_id).map_err(|_| KanbanBoardError::NotACard {
            id: card_id.to_owned(),
        })?;
        let mut items = vec![id.clone()];
        for item in view.head.sources_into(&id, WorkEdgeKind::On) {
            if view.head.node(&item)?.kind == WorkNodeKind::Question {
                items.extend(view.head.sources_into(&item, WorkEdgeKind::Answers));
            }
            items.push(item);
        }
        for id in items {
            let node = view.head.node(&id)?;
            if let Some(report) = crate::card_write::write_embedding_status(work, &node).await
                && report.failure.is_some()
            {
                read.embedding_warnings.push(report);
            }
        }
    }
    let names = settings.board_names().await?;
    if let Some(card) = read.card.as_mut() {
        settings_requests_now(work, settings, &mut card.questions).await?;
        name_tagged_run(card, &names);
    }
    if let Some(card) = read.free_card.as_mut() {
        settings_requests_now(work, settings, &mut card.questions).await?;
        name_tagged_free(card, &names);
    }
    Ok(read)
}

/// Conditional detail for the trusted person surface, including private columns.
/// A racing write refuses the response instead of labeling newer detail with an old token.
pub async fn kanban_card_detail(
    work: &WorkGraph,
    settings: &SettingsDb,
    request: &crate::dto::KanbanCardDetailRequest,
) -> Result<crate::dto::KanbanCardDetailResponse, KanbanBoardError> {
    use crate::dto::KanbanCardDetailResponse as Response;
    let id = crate::parse_node_id(&request.id).map_err(|_| KanbanBoardError::NotACard {
        id: request.id.clone(),
    })?;
    if WorkNodeKind::of_id(&id) != Some(WorkNodeKind::Card) {
        return Err(KanbanBoardError::NotACard {
            id: request.id.clone(),
        });
    }
    let before = work.board_header_capture(&id).await?;
    let Some(header) = before.header.as_ref().filter(|header| !header.deleted) else {
        // Match the existing detail surface's missing/non-card distinction.
        return match work.node_version_at(&id, before.graph_pin).await {
            Ok(node) if node.node.kind != WorkNodeKind::Card => Err(KanbanBoardError::NotACard {
                id: request.id.clone(),
            }),
            Ok(_) if before.header.is_none() => Err(corrupt(&id, "current card has no header")),
            Ok(_) | Err(WorkError::Storage(StorageError::NodeNotFound { .. })) => {
                Ok(Response::Missing)
            }
            Err(error) => Err(error.into()),
        };
    };
    // Existence/type precede matching. Person detail permits all private columns,
    // unlike agent delivery; this token grants no authority on an agent surface.
    let token = hylla_model::BoardEmbeddingIdentity::from_public_fields(BTreeMap::from([
        ("domain".into(), "hylla.work.card.detail.v1".into()),
        ("store".into(), before.store_id.clone()),
        ("card".into(), id.to_string()),
        ("header".into(), header.last_change.to_string()),
        ("version".into(), header.card_version.clone()),
        // Stages and other recipients can change without changing outstanding count.
        ("metadata".into(), before.revision.to_string()),
        ("settings".into(), before.settings_digest.clone()),
    ]))
    .declaration_digest();
    if request.if_none_match.as_deref() == Some(token.as_str()) {
        return Ok(Response::Unchanged { token });
    }
    let detail = kanban_card_now(work, settings, &request.id).await?;
    let after = work.board_header_capture(&id).await?;
    if before != after {
        return Err(KanbanBoardError::DetailChanged {
            id: request.id.clone(),
        });
    }
    if detail.card.is_none() && detail.free_card.is_none() {
        return Ok(Response::Missing);
    }
    Ok(Response::Fresh {
        token,
        detail: Box::new(detail),
    })
}

/// How far `item` has got with each of its recipients, in the order recorded.
fn receipts(head: &WorkHead, item: &NodeId) -> Result<Vec<KanbanReceipt>, KanbanBoardError> {
    let rows = match head.receipts_of(item) {
        Ok(rows) => rows,
        Err(WorkError::CurrentMetadataUnavailable { .. }) => Vec::new(),
        Err(other) => return Err(other.into()),
    };
    Ok(rows
        .into_iter()
        .map(|r| KanbanReceipt {
            to: r.to,
            stage: r.stage.as_str().to_owned(),
            at: r.at,
        })
        .collect())
}

/// Everyone who has written on a card: its maker first, then each other
/// author of a comment, question, answer or outcome once, by name. The one
/// list the screen's "Respond all" addresses and every board write checks a
/// recipient against, so the two never disagree.
#[must_use]
pub fn card_writers(
    maker: &str,
    comments: &[KanbanEntry],
    questions: &[KanbanQuestion],
    outcomes: &[KanbanEntry],
) -> Vec<String> {
    let others: BTreeSet<&str> = comments
        .iter()
        .chain(outcomes)
        .map(|e| e.author.as_str())
        .chain(questions.iter().flat_map(|q| {
            std::iter::once(q.author.as_str()).chain(q.answers.iter().map(|a| a.author.as_str()))
        }))
        .filter(|name| *name != maker)
        .collect();
    std::iter::once(maker)
        .chain(others)
        .map(str::to_owned)
        .collect()
}

/// One attachment's record, looked up by its id and nothing else, without
/// touching the file: what a caller needs to refuse a file by its recorded
/// size before any byte is read.
///
/// # Errors
/// An id that names no attachment, or a storage failure.
pub async fn attachment_meta(
    work: &WorkGraph,
    attachment_id: &str,
) -> Result<KanbanAttachment, KanbanBoardError> {
    let unknown = || {
        KanbanBoardError::Work(WorkError::UnknownAttachment {
            id: attachment_id.to_owned(),
        })
    };
    let id = crate::parse_node_id(attachment_id).map_err(|_| unknown())?;
    attachment_read_back(work, &work.attachment(&id).await?).await
}

/// Whether the owner trusts `file` to be opened: the folder rule every
/// surface shares (DL-428, DL-459, DL-677 item 3), through
/// [`SettingsDb::file_open_trust`].
async fn file_trust(
    settings: &SettingsDb,
    file: &hylla_work::AttachmentFile,
) -> Result<FileTrust, SettingsError> {
    settings.file_open_trust(file.path(), file.sha256()).await
}

/// Records that the person trusts a file they attached themselves (DL-534
/// item 1): they chose it, so opening it asks nothing. Only a surface the
/// person attaches on calls this; a file an agent attaches is still asked
/// about.
///
/// # Errors
/// A storage failure.
pub(crate) async fn trust_own_file(
    settings: &SettingsDb,
    file: &hylla_work::AttachmentFile,
) -> Result<(), SettingsError> {
    settings
        .file_trust_own_attach(file.path(), file.sha256())
        .await
}

/// Records a per-file "Don't open" about `file`. See [`file_trust`].
async fn record_file_trust(
    settings: &SettingsDb,
    file: &hylla_work::AttachmentFile,
    decision: TrustDecision,
) -> Result<(), SettingsError> {
    settings
        .file_trust_set(file.path(), file.sha256(), decision)
        .await
}

/// What Hylla knows about a linked file and whether the owner trusts it: what
/// the "trust this file?" prompt shows. Read from the work graph and the
/// stored decisions; the file itself is not touched.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AttachmentTrust {
    /// Work-graph node id of the attachment.
    pub attachment_id: String,
    /// `trusted`, `denied`, `changed` (decided when the content was
    /// different) or `unknown` (never asked).
    pub state: String,
    /// The file's name, its last path segment.
    pub file_name: String,
    /// The file's full path on the desktop.
    pub path: String,
    /// Size in bytes when attached.
    pub size: u64,
    /// Media type, e.g. `application/pdf`.
    pub media_type: String,
    /// Lowercase hex SHA-256 when attached.
    pub sha256: String,
    /// The name whoever attached it gave. Hylla records it and cannot check it.
    pub attached_by: String,
    /// The kind of node it hangs on: `card`, `comment`, `question`, `answer`
    /// or `outcome`.
    pub attached_to: String,
    /// The title of the card that node belongs to; absent when the card has
    /// no title or cannot be reached.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card_title: Option<String>,
    /// For a file a link pinned to a commit, that commit: the file is
    /// opened as the commit holds it, and `path`, `size` and `sha256` are
    /// its bytes there. Absent for any other file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// The folder a "trust" answer covers: the one the file lives in, so
    /// every file in it opens after one answer (DL-428 item 1). Absent only
    /// for a file whose folder is the filesystem root, which no answer may
    /// trust whole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// The trusted folder the file sits inside, when it is in one: then only
    /// a "Don't open" kept for this file holds it back (DL-428 item 4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trusted_folder: Option<String>,
}

fn trust_state(trust: FileTrust) -> &'static str {
    match trust {
        FileTrust::Trusted => "trusted",
        FileTrust::Denied => "denied",
        FileTrust::Changed => "changed",
        FileTrust::Unknown => "unknown",
    }
}

/// The node an attachment hangs on, and the card that node belongs to.
async fn attached_to(
    work: &WorkGraph,
    attachment: &NodeId,
) -> Result<(WorkNodeKind, Option<String>), KanbanBoardError> {
    let target = work
        .edges_from(attachment)
        .await?
        .into_iter()
        .find(|e| e.kind == WorkEdgeKind::AttachedTo)
        .ok_or_else(|| corrupt(attachment, "attachment hangs on nothing"))?
        .to;
    let mut node = work.node(&target).await?;
    let kind = node.kind;
    // An answer is two steps from its card; anything further is not a shape
    // the board writes, and the prompt then names no card rather than guess.
    for _ in 0..2 {
        if node.kind == WorkNodeKind::Card {
            break;
        }
        let up = work
            .edges_from(&node.id)
            .await?
            .into_iter()
            .find(|e| matches!(e.kind, WorkEdgeKind::On | WorkEdgeKind::Answers));
        match up {
            Some(edge) => node = work.node(&edge.to).await?,
            None => return Ok((kind, None)),
        }
    }
    let title = (node.kind == WorkNodeKind::Card)
        .then_some(node.title)
        .flatten();
    Ok((kind, title))
}

async fn trust_facts(
    work: &WorkGraph,
    settings: &SettingsDb,
    node: &WorkNode,
    trust: FileTrust,
) -> Result<AttachmentTrust, KanbanBoardError> {
    let file = file_of(node)?;
    trust_facts_of(work, settings, node, file, trust).await
}

/// [`trust_facts`] about `file`: the attached record, or the file as it is
/// now when a link is followed.
async fn trust_facts_of(
    work: &WorkGraph,
    settings: &SettingsDb,
    node: &WorkNode,
    file: &hylla_work::AttachmentFile,
    trust: FileTrust,
) -> Result<AttachmentTrust, KanbanBoardError> {
    let (on, card_title) = attached_to(work, &node.id).await?;
    let folder = match SettingsDb::file_trust_folder(file.path()) {
        Ok(folder) => Some(folder.into_string()),
        Err(SettingsError::TrustPathTooBroad { .. }) => None,
        Err(other) => return Err(other.into()),
    };
    let trusted_folder = settings
        .file_trusted_folder(file.path())
        .await?
        .map(camino::Utf8PathBuf::into_string);
    Ok(AttachmentTrust {
        attachment_id: node.id.as_str().to_owned(),
        state: trust_state(trust).to_owned(),
        file_name: file.file_name().to_owned(),
        path: file.path().to_owned(),
        size: file.size(),
        media_type: file.media_type().to_owned(),
        sha256: file.sha256().to_owned(),
        attached_by: node.author.as_str().to_owned(),
        attached_to: match on {
            WorkNodeKind::Card => "card",
            WorkNodeKind::Comment => "comment",
            WorkNodeKind::Question => "question",
            WorkNodeKind::Answer => "answer",
            WorkNodeKind::Outcome => "outcome",
            // No write hangs a file on any other kind; its stored name says
            // which, rather than a wrong plain word.
            other => other.as_str(),
        }
        .to_owned(),
        card_title,
        commit: match file.pinned() {
            Some(hylla_work::LinkPin::Git { commit, .. }) => Some(commit.clone()),
            _ => None,
        },
        folder,
        trusted_folder,
    })
}

fn attachment_node_id(attachment_id: &str) -> Result<NodeId, KanbanBoardError> {
    crate::parse_node_id(attachment_id).map_err(|_| {
        KanbanBoardError::Work(WorkError::UnknownAttachment {
            id: attachment_id.to_owned(),
        })
    })
}

pub(crate) fn file_of(node: &WorkNode) -> Result<&hylla_work::AttachmentFile, KanbanBoardError> {
    node.attachment
        .as_ref()
        .ok_or_else(|| corrupt(&node.id, "attachment node carries no file"))
}

/// Records the owner's answer for attachment `attachment_id` and returns the
/// file's facts with its new state. The file is named by its attachment id
/// only, so a decision can be made only about a file a card already links.
///
/// "Trusted" trusts the FOLDER the file lives in, so every file in it opens
/// from now on (DL-428 item 1); "Denied" is remembered for this one file
/// (DL-428 item 2), never for its folder.
///
/// THIS IS THE OWNER'S ANSWER. Only a surface a person answers on may call
/// it; no agent tool does.
///
/// # Errors
/// An id that names no attachment, a decision of `Unknown`, a file whose
/// folder is the filesystem root, or a storage failure.
pub async fn attachment_trust_set(
    work: &WorkGraph,
    settings: &SettingsDb,
    attachment_id: &str,
    decision: TrustDecision,
) -> Result<AttachmentTrust, KanbanBoardError> {
    let (node, file) = linked_file_now(work, settings, attachment_id).await?;
    match decision {
        TrustDecision::Trusted => {
            settings.file_trust_grant_folder(file.path()).await?;
        }
        other => record_file_trust(settings, &file, other).await?,
    }
    let now = file_trust(settings, &file).await?;
    trust_facts_of(work, settings, &node, &file, now).await
}

/// The attachment `attachment_id` and its file as it is on disk now, sized
/// within the declared limit. A link is followed to the file as it stands, so
/// the owner's answer is about these bytes: a file changed since it was
/// attached, or since the answer, is asked about again.
async fn linked_file_now(
    work: &WorkGraph,
    settings: &SettingsDb,
    attachment_id: &str,
) -> Result<(WorkNode, hylla_work::AttachmentFile), KanbanBoardError> {
    let id = attachment_node_id(attachment_id)?;
    let limits = settings
        .attachment_limits()
        .await?
        .ok_or(KanbanBoardError::AttachmentLimitsUndeclared)?;
    let policy = hylla_work::AttachPolicy::new(limits.max_bytes);
    Ok(work.attachment_now(&id, &policy).await?)
}

/// What Hylla knows about the file attachment `attachment_id` links to, as
/// it is on disk now, and whether the owner trusts those bytes: what a
/// surface needs before it opens the file where every file opens, and what
/// the "trust this file?" prompt shows. The file is read to hash it, within
/// the declared size limit, and nothing is written.
///
/// # Errors
/// An id that names no attachment, no declared limit, a file gone or over
/// the limit, or a storage failure.
pub async fn attachment_trust(
    work: &WorkGraph,
    settings: &SettingsDb,
    attachment_id: &str,
) -> Result<AttachmentTrust, KanbanBoardError> {
    let (node, file) = linked_file_now(work, settings, attachment_id).await?;
    let now = file_trust(settings, &file).await?;
    trust_facts_of(work, settings, &node, &file, now).await
}

/// The owner's answer from its wire word. Only the two answers a person can
/// give parse; anything else is refused in words, before any write.
///
/// # Errors
/// The refusal, naming the two words.
pub fn owner_decision(word: &str) -> Result<TrustDecision, String> {
    match word {
        "trusted" => Ok(TrustDecision::Trusted),
        "denied" => Ok(TrustDecision::Denied),
        other => Err(format!(
            "unknown decision {other:?} (expected \"trusted\" or \"denied\")"
        )),
    }
}

/// One stored file decision, for the Settings list.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FileTrustRow {
    /// The file's full path.
    pub path: String,
    /// `trusted` or `denied`.
    pub decision: String,
    /// When it was decided, Unix seconds.
    pub decided_at: i64,
}

/// Every stored file decision, by path.
///
/// # Errors
/// A malformed row or a storage failure.
pub async fn file_trust_rows(settings: &SettingsDb) -> Result<Vec<FileTrustRow>, SettingsError> {
    Ok(settings
        .file_trust_list()
        .await?
        .into_iter()
        .map(|row| FileTrustRow {
            path: row.path.into_string(),
            decision: match row.decision {
                TrustDecision::Trusted => "trusted",
                // `Unknown` is never stored; a row that is not trusted is
                // shown as not trusted.
                TrustDecision::Denied | TrustDecision::Unknown => "denied",
            }
            .to_owned(),
            decided_at: row.decided_at.unix_timestamp(),
        })
        .collect())
}

/// One attachment's record and bytes, looked up by its id and nothing else.
/// Refused unless the owner trusts the file, before the file is touched; then
/// checked against the size limit `settings` declares before a byte is read,
/// then verified against the size and hash recorded when it was attached.
/// The bytes are held in memory only; nothing is written.
///
/// Every reader of a linked file's bytes, on the desktop, the phone and the
/// dev server, comes through here, so the trust check cannot be skipped by
/// choosing another reader.
///
/// # Errors
/// An id that names no attachment, no declared limit, a file the owner has
/// not trusted, a file over the limit, a file gone or changed since it was
/// attached, or a storage failure; each says which in plain words.
pub async fn attachment_read(
    work: &WorkGraph,
    settings: &SettingsDb,
    attachment_id: &str,
) -> Result<(KanbanAttachment, Vec<u8>), KanbanBoardError> {
    let id = attachment_node_id(attachment_id)?;
    let limits = settings
        .attachment_limits()
        .await?
        .ok_or(KanbanBoardError::AttachmentLimitsUndeclared)?;
    let record = work.attachment(&id).await?;
    let trust = file_trust(settings, file_of(&record)?).await?;
    if trust != FileTrust::Trusted {
        return Err(KanbanBoardError::AttachmentUntrusted(Box::new(
            trust_facts(work, settings, &record, trust).await?,
        )));
    }
    let policy = hylla_work::AttachPolicy::new(limits.max_bytes);
    let (node, bytes) = work.read_attachment(&record.id, &policy).await?;
    Ok((attachment_read_back(work, &node).await?, bytes))
}

/// What a linked file reads as by its pin, without its bytes: those come in
/// parts through [`attachment_read`], which reads the same pin, so a reader
/// on the phone never needs more than one frame for this answer.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum LinkRead {
    /// The pinned bytes can be shown.
    Pinned {
        /// The attachment, as the board shows it.
        attachment: KanbanAttachment,
        /// Whether today's file differs from the pinned one, and why that
        /// cannot be told when it cannot.
        changed: hylla_work::Changed,
        /// How many lines the pinned bytes hold.
        lines: u64,
        /// The commit it is pinned to; absent for a file pinned by its bytes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        commit: Option<String>,
        /// The branch "changed since" compares with; absent for a file
        /// pinned by its bytes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        branch: Option<String>,
    },
    /// The pinned commit cannot be read; nothing is shown in its place.
    RevisionUnavailable {
        /// The attachment, as the board shows it.
        attachment: KanbanAttachment,
        /// The pinned commit.
        commit: String,
        /// Why.
        reason: hylla_work::RevisionReason,
        /// The full reason, for "More".
        detail: String,
    },
    /// A file pinned by its bytes changed; other lines are never shown in
    /// their place.
    ContentChanged {
        /// The attachment, as the board shows it.
        attachment: KanbanAttachment,
    },
    /// A file pinned by its bytes is gone.
    ContentGone {
        /// The attachment, as the board shows it.
        attachment: KanbanAttachment,
        /// Why it cannot be read.
        reason: String,
    },
    /// The owner has not trusted the file: nothing was read, not the
    /// repository and not the file.
    TrustRequired {
        /// What the "trust this file?" prompt shows.
        trust: AttachmentTrust,
    },
}

/// What the file linked through attachment `attachment_id` reads as by its
/// pin. The owner's trust is checked first, from the record
/// alone; only then is the repository or the file read.
///
/// # Errors
/// An id that names no attachment, no declared limit, an attachment no link
/// pinned, a pin that disagrees with its commit, or a storage failure.
pub async fn link_read(
    work: &WorkGraph,
    settings: &SettingsDb,
    attachment_id: &str,
) -> Result<LinkRead, KanbanBoardError> {
    let id = attachment_node_id(attachment_id)?;
    // A link opens only what its reader may see, asked of the one access
    // check before the file is read (DL-691 item 3); one it may not is
    // said as no attachment at all. The check reads only where the file
    // lives, so opening a link costs the same on any board.
    let at = work.high_water().await?;
    if !Sight::person()
        .sees_at(work, at, None, Subject::Attachment(&id))
        .await?
    {
        return Err(KanbanBoardError::Work(WorkError::UnknownAttachment {
            id: attachment_id.to_owned(),
        }));
    }
    let limits = settings
        .attachment_limits()
        .await?
        .ok_or(KanbanBoardError::AttachmentLimitsUndeclared)?;
    let record = work.attachment(&id).await?;
    let trust = file_trust(settings, file_of(&record)?).await?;
    let policy = hylla_work::AttachPolicy::new(limits.max_bytes);
    let (node, read) = work.read_pinned_attachment(&id, &policy, trust).await?;
    if let hylla_work::PinnedRead::TrustRequired { trust } = read {
        return Ok(LinkRead::TrustRequired {
            trust: trust_facts(work, settings, &node, trust).await?,
        });
    }
    let attachment = attachment_read_back(work, &node).await?;
    Ok(match read {
        hylla_work::PinnedRead::Pinned { bytes, changed } => {
            let (commit, branch) = match file_of(&node)?.pinned() {
                Some(hylla_work::LinkPin::Git { commit, branch, .. }) => {
                    (Some(commit.clone()), Some(branch.clone()))
                }
                _ => (None, None),
            };
            LinkRead::Pinned {
                attachment,
                changed,
                lines: hylla_work::line_count(&bytes),
                commit,
                branch,
            }
        }
        hylla_work::PinnedRead::RevisionUnavailable {
            commit,
            reason,
            detail,
        } => LinkRead::RevisionUnavailable {
            attachment,
            commit,
            reason,
            detail,
        },
        hylla_work::PinnedRead::ContentChanged { .. } => LinkRead::ContentChanged { attachment },
        hylla_work::PinnedRead::ContentGone { reason, .. } => {
            LinkRead::ContentGone { attachment, reason }
        }
        hylla_work::PinnedRead::TrustRequired { trust } => LinkRead::TrustRequired {
            trust: trust_facts(work, settings, &node, trust).await?,
        },
    })
}

/// Why an attachment could not be read, for the person looking at it.
/// `error` is short, starts with a capital and names the file by its name
/// alone; `detail` is the full text, desktop path and reason included, shown
/// only when the reader asks for more. Serialized with `error` so the client
/// reads it as its structured wire error.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AttachmentRefusal {
    /// What went wrong and what to do, in one or two short sentences.
    pub error: String,
    /// The full text behind "More"; absent when there is nothing more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Present only when the file was refused for want of the owner's trust:
    /// what the "trust this file?" prompt shows. A client branches on this
    /// field, never on the words. Boxed so a refusal stays a small error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trust: Option<Box<AttachmentTrust>>,
}

impl AttachmentRefusal {
    /// A refusal with nothing more to show.
    #[must_use]
    pub fn plain(error: impl Into<String>) -> Self {
        Self {
            error: error.into(),
            detail: None,
            trust: None,
        }
    }

    /// A refusal whose full text waits behind "More".
    #[must_use]
    pub fn with_detail(error: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            error: error.into(),
            detail: Some(detail.into()),
            trust: None,
        }
    }
}

/// The short words for a file the owner has not trusted, by its state. They
/// name the file, never its path, so the phone can show them as they are.
#[must_use]
pub fn untrusted_words(trust: &AttachmentTrust) -> String {
    let file = sentence(&the_file(&trust.path));
    match trust.state.as_str() {
        "denied" => format!("You chose not to open {}.", the_file(&trust.path)),
        "changed" => format!("{file} changed since you decided. Hylla asks again."),
        _ => format!("{file} is outside every folder you trust. Hylla asks first."),
    }
}

/// `"the file <name>"` for a recorded path, by its last segment only, so no
/// folder is named; a path with no usable name is `"this file"`.
#[must_use]
pub fn the_file(path: &str) -> String {
    match std::path::Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
    {
        Some(name) => format!("the file {name}"),
        None => "this file".to_owned(),
    }
}

/// `s` with its first letter a capital, so every refusal reads as a sentence.
#[must_use]
pub fn sentence(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// `e` as the desktop says it: the short words name the file, never its
/// path; the detail gives the full path, and why where there is a why, one
/// labelled line each.
#[must_use]
pub fn attachment_refusal(e: &KanbanBoardError) -> AttachmentRefusal {
    use hylla_work::WorkError as W;
    let (error, detail) = match e {
        KanbanBoardError::AttachmentUntrusted(trust) => {
            return AttachmentRefusal {
                error: untrusted_words(trust),
                detail: Some(format!("File: {}", trust.path)),
                trust: Some(trust.clone()),
            };
        }
        KanbanBoardError::Work(W::AttachmentGone { path, reason }) => (
            sentence(&format!(
                "{} was moved or deleted after it was attached.",
                the_file(path)
            )),
            format!("File: {path}\nWhy: {reason}"),
        ),
        KanbanBoardError::Work(W::AttachmentChanged { path }) => (
            sentence(&format!(
                "{} changed after it was attached. Attach it again to share the new version.",
                the_file(path)
            )),
            format!("File: {path}"),
        ),
        KanbanBoardError::Work(W::AttachmentTooLarge {
            path,
            size,
            max_bytes,
        }) => (
            sentence(&format!(
                "{} is {}, over the {} limit. To open it, raise \"{}\" in Settings.",
                the_file(path),
                hylla_work::plain_size(*size),
                hylla_work::plain_size(*max_bytes),
                hylla_settings::ATTACHMENT_LIMIT_NAME
            )),
            format!("File: {path}"),
        ),
        KanbanBoardError::Work(W::AttachmentRefused { path, reason }) => (
            format!(
                "Hylla will not read {}. Select More to see why.",
                the_file(path)
            ),
            format!("File: {path}\nWhy: {reason}"),
        ),
        KanbanBoardError::Work(W::UnknownAttachment { id }) => (
            "This file is no longer on the board.".to_owned(),
            format!("Id: {id}"),
        ),
        // Following a link reads the file where it is now.
        KanbanBoardError::Work(W::AttachmentPath { path, reason }) => (
            sentence(&format!(
                "{} can't be read where it was attached. Select More to see why.",
                the_file(path)
            )),
            format!("File: {path}\nWhy: {reason}"),
        ),
        // A linked commit that is gone is said so; today's file is never
        // shown in its place.
        KanbanBoardError::Work(W::Link(hylla_work::LinkError::RevisionUnavailable {
            path,
            commit,
            detail,
            ..
        })) => (
            format!("Can't show the linked version of {}.", the_file(path)),
            format!("File: {path}\nCommit: {commit}\nWhy: {detail}"),
        ),
        // Already short, capitalised and path-free.
        KanbanBoardError::AttachmentLimitsUndeclared => {
            return AttachmentRefusal::plain(e.to_string());
        }
        _ => (
            "Hylla could not read this file.".to_owned(),
            format!("Error: {e}"),
        ),
    };
    AttachmentRefusal::with_detail(error, detail)
}

/// The thread on `card`, each part in the order it was added, so a card reads
/// as it was written, the same on every read. This is the person's board
/// read, which sees every card version, private columns included.
async fn card_thread(head: &WorkHead, card: &NodeId) -> Result<CardThread, KanbanBoardError> {
    let sight = Sight::person();
    let mut thread = CardThread {
        comments: Vec::new(),
        questions: Vec::new(),
        outcomes: Vec::new(),
        escalated: None,
    };
    for from in head.sources_into(card, WorkEdgeKind::On) {
        let read = head.version(&from)?;
        let node = read.node;
        match node.kind {
            WorkNodeKind::Comment => {
                thread.comment(&node, read.window.version_start);
                thread.comments.push(entry(head, node)?);
            }
            WorkNodeKind::Outcome => thread.outcomes.push(entry(head, node)?),
            WorkNodeKind::Question => {
                let content: Result<_, KanbanBoardError> = async {
                    let mut answers = Vec::new();
                    for answer in head.sources_into(&node.id, WorkEdgeKind::Answers) {
                        answers.push(entry(head, head.node(&answer)?)?);
                    }
                    let caused_by = followed_up(head, &node.id)?;
                    let (title, body) = head.card_question_words(&sight, &node, card).await?;
                    Ok((answers, caused_by, title, body))
                }
                .await;
                let (answers, caused_by, title, body, error) = match content {
                    Ok((answers, caused_by, title, body)) => {
                        (answers, caused_by, title, body, None)
                    }
                    Err(error) => (
                        Vec::new(),
                        None,
                        None,
                        String::new(),
                        Some(format!("Cannot read question {}: {error}", node.id)),
                    ),
                };
                let settings_request = if error.is_none() {
                    settings_request(node.settings_approval.as_ref())
                } else {
                    None
                };
                thread.questions.push(KanbanQuestion {
                    error,
                    settings_request,
                    attachments: attachments(head, &node.id)?,
                    receipts: receipts(head, &node.id)?,
                    receipts_unavailable: !head.current_metadata_available(),
                    id: node.id.as_str().to_owned(),
                    author: node.author.as_str().to_owned(),
                    title,
                    body,
                    label: node.label,
                    notify: node.notify,
                    caused_by,
                    answers,
                    to: node.to,
                    sent_at: node.sent_at,
                    links: person_links(head, node.links)?,
                });
            }
            // The work graph admits `on` only from the three kinds above.
            other => return Err(corrupt(&node.id, format!("{other:?} node is `on` a card"))),
        }
    }
    Ok(thread)
}

/// The question `question` follows up. `caused_by` admits any target, so only
/// a question target makes a follow-up; two would leave the viewer unable to
/// say which one it replies to.
fn followed_up(head: &WorkHead, question: &NodeId) -> Result<Option<String>, KanbanBoardError> {
    let mut prior = None;
    for edge in head.edges_from(question)? {
        if edge.kind != WorkEdgeKind::CausedBy
            || head.node(&edge.to)?.kind != WorkNodeKind::Question
        {
            continue;
        }
        if prior.replace(edge.to.as_str().to_owned()).is_some() {
            return Err(corrupt(
                question,
                "question follows up more than one question",
            ));
        }
    }
    Ok(prior)
}

/// The step a card projects, read off its key under its run's key.
fn step_of_card(card: &NodeId, key: &str, run_key: &str) -> Result<String, KanbanBoardError> {
    let step = key
        .strip_prefix(run_key)
        .and_then(|s| s.strip_prefix(':'))
        .ok_or_else(|| {
            corrupt(
                card,
                format!("key {key:?} is not under run key {run_key:?}"),
            )
        })?;
    unescape(card, step)
}

/// `(run_id, step_key)` of the step `card` projects, read the way the board
/// reads it so an answer resumes exactly the step the board shows.
///
/// # Errors
/// A card with no run, a key the projection did not write, or storage failure.
#[cfg(feature = "card-answer")]
pub(crate) async fn card_run_step(
    work: &WorkGraph,
    card: &NodeId,
) -> Result<(String, String), KanbanBoardError> {
    let scope = Scope::Artifact(ArtifactRef::new(WORK_ARTIFACT_ID, WORK_BRANCH)?);
    let run_node = work
        .edges_from(card)
        .await?
        .into_iter()
        .find(|e| e.kind == WorkEdgeKind::StepOf)
        .map(|e| e.to)
        .ok_or_else(|| corrupt(card, "card carries no step_of edge"))?;
    let run_key = work
        .storage()
        .get_node(&scope, &run_node)
        .await?
        .core
        .name
        .to_string();
    let card_key = work.storage().get_node(&scope, card).await?.core.name;
    Ok((
        unescape(&run_node, &run_key)?,
        step_of_card(card, card_key.as_str(), &run_key)?,
    ))
}

/// Where one listed card lands on the board.
pub(crate) enum BoardEntry {
    /// A run's step card.
    Run(KanbanCard),
    /// A card tied to no run.
    Free(KanbanFreeCard),
    /// A card tied to no run and archived: off the board, in the Archived
    /// lane.
    Archived(KanbanFreeCard),
}

/// The board entry for the card `id`. The view is pinned at one write, so a
/// card deleted while the board is read is either wholly here or wholly gone;
/// a thread row missing under a card that is open is corruption and fails.
async fn board_entry(
    head: &WorkHead,
    id: &NodeId,
    runs: &BTreeMap<NodeId, (String, KanbanRun)>,
    created: &BTreeMap<NodeId, WorkNodeVersion>,
    order: &BoardOrder,
) -> Result<Option<BoardEntry>, KanbanBoardError> {
    let id = id.clone();
    let current = head.version(&id)?;
    let card = current.node;
    let origin = created
        .get(&id)
        .ok_or_else(|| corrupt(&id, "card at HEAD has no first version"))?;
    // HEAD's author is whoever last moved or edited the card; its first version's wrote it.
    let author = origin.node.author.as_str().to_owned();
    let created_at = origin.window.version_start;
    // Shared with every other board reader, so "changed since" means one thing.
    let updated_seq = write_number(head.thread_latest(&id)?);
    let touched_seq = write_number(head.card_touched(&id)?);
    let edges = head.edges_from(&id)?;
    let step_of = edges
        .iter()
        .find(|e| e.kind == WorkEdgeKind::StepOf)
        .map(|e| e.to.clone());
    let parent = edges
        .iter()
        .find(|e| e.kind == WorkEdgeKind::ChildOf)
        .map(|e| e.to.as_str().to_owned());
    // A run's card keeps its column in its body; a card tied to no run
    // carries a column field, and one with neither has no place on the board.
    let run_node = match (step_of, card.column) {
        (Some(run_node), None) => run_node,
        (None, Some(column)) => {
            let title = card
                .title
                .ok_or_else(|| corrupt(&id, "card tied to no run carries no title"))?;
            let thread = card_thread(head, &id).await?;
            let archived = card.archived;
            // The card's first version carries when it was sent: a move or an
            // edit rewrites the row but never re-sends it. Who it goes to is
            // the card's own now, which a recipients change sets.
            let free = KanbanFreeCard {
                attachments: attachments(head, &id)?,
                receipts: receipts(head, &id)?,
                receipts_unavailable: !head.current_metadata_available(),
                writers: card_writers(
                    &author,
                    &thread.comments,
                    &thread.questions,
                    &thread.outcomes,
                ),
                to: card.to.clone(),
                sent_at: origin.node.sent_at.clone(),
                id: id.as_str().to_owned(),
                position: if archived {
                    None
                } else {
                    order.position(&column, &id)
                },
                title,
                column,
                branch: card.branch,
                body: card.body,
                version: card.uuid.to_string(),
                author,
                created_seq: write_number(created_at),
                topped_seq: thread.topped(created_at),
                updated_seq,
                comments: thread.comments,
                questions: thread.questions,
                outcomes: thread.outcomes,
                pinned: card.pinned,
                kind: card.card_kind,
                colour: card.colour,
                archived,
                touched_seq,
                thread_held: true,
                links: person_links(head, card.links)?,
                parent,
            };
            // Archived means off the board, into the Archived lane; the card
            // and its thread stay stored.
            return Ok(Some(if archived {
                BoardEntry::Archived(free)
            } else {
                BoardEntry::Free(free)
            }));
        }
        (Some(_), Some(_)) => {
            return Err(corrupt(
                &id,
                "card is a run step and carries its own column",
            ));
        }
        (None, None) => {
            return Err(corrupt(
                &id,
                "card carries neither a step_of edge nor a column of its own",
            ));
        }
    };
    let column = card.body;
    let (run_key, run) = runs
        .get(&run_node)
        .ok_or_else(|| corrupt(&id, format!("step_of names {run_node}, not a run at HEAD")))?;
    let step_key = step_of_card(&id, head.key(&id)?, run_key)?;
    let thread = card_thread(head, &id).await?;
    Ok(Some(BoardEntry::Run(KanbanCard {
        writers: card_writers(
            &author,
            &thread.comments,
            &thread.questions,
            &thread.outcomes,
        ),
        attachments: attachments(head, &id)?,
        position: order.position(&column, &id),
        id: id.as_str().to_owned(),
        run_id: run.run_id.clone(),
        step_key,
        column,
        author,
        created_seq: write_number(created_at),
        topped_seq: thread.topped(created_at),
        updated_seq,
        touched_seq,
        thread_held: true,
        comments: thread.comments,
        questions: thread.questions,
        outcomes: thread.outcomes,
    })))
}

/// The board DTO: declared columns in declared order, every run and card at
/// HEAD, who `person` is and whom their writes go to by default. Fully
/// drained; nothing is capped.
///
/// # Errors
/// A settings or storage failure, a malformed `board.recipients` row, or a
/// card with neither a run nor a column of its own, a key the projection did
/// not write, or a run key disagreeing with its card's key.
pub async fn kanban_board(
    work: &WorkGraph,
    settings: &SettingsDb,
    person: Option<&Author>,
) -> Result<KanbanBoard, KanbanBoardError> {
    let mut columns = declared_columns(settings).await?;
    let recipients_default = default_recipients(settings).await?;
    let people = board_people(settings).await?;
    let looks = board_looks(settings).await?;
    let mut view = BoardView::read_now(work, settings).await?;
    let cards = view.head.ids_of(WorkNodeKind::Card);
    view.head
        .prepare_card_question_words(&Sight::person(), &cards)
        .await?;
    for column in &mut columns {
        column.order = view
            .order
            .columns
            .get(&column.name)
            .map(|ids| ids.iter().map(|id| id.as_str().to_owned()).collect())
            .unwrap_or_default();
    }

    let mut cards = Vec::new();
    let mut free_cards = Vec::new();
    let mut archived_cards = Vec::new();
    let mut archived_count = 0;
    for id in view.head.ids_of(WorkNodeKind::Card) {
        match view.entry(&id).await? {
            Some(BoardEntry::Run(card)) => cards.push(card),
            Some(BoardEntry::Free(card)) => free_cards.push(card),
            Some(BoardEntry::Archived(card)) => {
                archived_count += 1;
                // A hidden lane ships no cards: every archived card with its
                // thread would grow each read without bound, past the phone
                // link's frame limit.
                if looks.archived_lane_shown {
                    archived_cards.push(card);
                }
            }
            None => {}
        }
    }
    cards.sort_by(|a, b| (&a.run_id, &a.step_key).cmp(&(&b.run_id, &b.step_key)));
    // The Archived lane reads most recently archived first.
    let archived_at = |card: &KanbanFreeCard| {
        view.order
            .archived
            .iter()
            .position(|id| id.as_str() == card.id)
    };
    archived_cards.sort_by_key(|card| archived_at(card));

    let names = settings.board_names().await?;
    for card in &mut cards {
        settings_requests_now(work, settings, &mut card.questions).await?;
        name_tagged_run(card, &names);
    }
    for card in free_cards.iter_mut().chain(archived_cards.iter_mut()) {
        settings_requests_now(work, settings, &mut card.questions).await?;
        name_tagged_free(card, &names);
    }

    let mut runs: Vec<KanbanRun> = view.runs.into_values().map(|(_, run)| run).collect();
    runs.sort_by(|a, b| a.run_id.cmp(&b.run_id));
    free_cards.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(KanbanBoard {
        columns,
        runs,
        cards,
        free_cards,
        person: person.map(|p| p.as_str().to_owned()),
        recipients_default,
        participants: people.participants,
        sessions: people.sessions,
        aliases: people.aliases,
        archived_cards,
        archived_count,
        archived_lane_shown: looks.archived_lane_shown,
        sub_cards_separate: looks.sub_cards_separate,
        card_kinds: looks.card_kinds,
        entry_labels: looks.entry_labels,
        colours: looks.colours,
    })
}

/// The board's own declarations beside its columns.
pub(crate) struct BoardLooks {
    pub(crate) archived_lane_shown: bool,
    pub(crate) sub_cards_separate: bool,
    pub(crate) card_kinds: Vec<KanbanTag>,
    pub(crate) entry_labels: Vec<KanbanTag>,
    pub(crate) colours: Vec<String>,
}

/// The kinds, labels and colours the board declares, and whether the
/// Archived lane shows.
pub(crate) async fn board_looks(settings: &SettingsDb) -> Result<BoardLooks, KanbanBoardError> {
    let tags = |list: Vec<hylla_settings::BoardTagDecl>| {
        list.into_iter()
            .map(|t| KanbanTag {
                name: t.name,
                label: t.label,
                colour: t.colour,
            })
            .collect()
    };
    Ok(BoardLooks {
        archived_lane_shown: settings.board_archived_lane().await?.shown,
        sub_cards_separate: settings.board_sub_cards().await?.separate,
        card_kinds: tags(
            settings
                .board_tags(hylla_settings::BoardTags::CardKinds)
                .await?,
        ),
        entry_labels: tags(
            settings
                .board_tags(hylla_settings::BoardTags::EntryLabels)
                .await?,
        ),
        colours: settings
            .board_colours()
            .await?
            .into_iter()
            .map(|c| c.name)
            .collect(),
    })
}

/// Who the board knows, as the screen's pickers read it.
pub(crate) struct BoardPeople {
    /// Every session connected within the declared window, the person and
    /// the declared defaults, each once by its current name, in that order.
    pub(crate) participants: Vec<String>,
    /// The sessions among them, each of which the person may remove.
    pub(crate) sessions: Vec<String>,
    /// Each older name and the current name it means.
    pub(crate) aliases: BTreeMap<String, String>,
}

/// The names the pickers offer and the aliases that lead to them. A session
/// is offered while it connected within `board.sessions`' window; one older
/// than that is still accepted when typed as `@name`, as
/// [`crate::card_write::addressed`] does.
///
/// # Errors
/// A malformed `board.recipients`, `board.aliases`, `board.sessions` or
/// identity row; no `board.sessions` row while a session is on the board,
/// as [`SettingsDb::board_sessions_shown`] refuses; or a settings read
/// failure.
pub(crate) async fn board_people(settings: &SettingsDb) -> Result<BoardPeople, KanbanBoardError> {
    let names = settings.board_names().await?;
    let sessions: Vec<String> = settings
        .board_sessions_shown()
        .await?
        .into_iter()
        .map(|i| i.name)
        .collect();
    let mut participants: Vec<String> = Vec::new();
    let others = std::iter::once(hylla_work::DEVELOPER.to_owned())
        .chain(default_recipients(settings).await?);
    for name in sessions.iter().cloned().chain(others) {
        let current = names.current(&name).to_owned();
        if !participants.contains(&current) {
            participants.push(current);
        }
    }
    Ok(BoardPeople {
        participants,
        sessions,
        aliases: names.aliases().clone(),
    })
}

/// The names `board.recipients` declares; empty when no row is declared, so
/// the person picks every recipient.
pub(crate) async fn default_recipients(
    settings: &SettingsDb,
) -> Result<Vec<String>, KanbanBoardError> {
    Ok(settings
        .board_recipients()
        .await?
        .map(|r| r.default)
        .unwrap_or_default())
}

/// The declared columns in declared order.
pub(crate) async fn declared_columns(
    settings: &SettingsDb,
) -> Result<Vec<KanbanColumn>, KanbanBoardError> {
    Ok(settings
        .vocab_column_list(None)
        .await?
        .items
        .into_iter()
        .map(|c| KanbanColumn {
            name: c.name,
            label: c.label,
            position: c.position,
            hidden: c.hidden,
            private: c.private,
            colour: c.colour,
            order: Vec::new(),
        })
        .collect())
}

/// The work graph pinned at one write, with what every card's entry needs.
pub(crate) struct BoardView {
    pub(crate) head: WorkHead,
    /// Run node id → (escaped key, run DTO).
    pub(crate) runs: BTreeMap<NodeId, (String, KanbanRun)>,
    pub(crate) created: BTreeMap<NodeId, WorkNodeVersion>,
    /// "Your order" at the same write, with every card a decision is ahead
    /// on where its answer will put it.
    pub(crate) order: BoardOrder,
    /// The decisions `settings.db` holds whose answers `work.db` does not yet.
    pub(crate) ahead: DecisionsAhead,
}

impl BoardView {
    /// A selected card keeps its rendering context without other discussions or history.
    async fn read_card(
        work: &WorkGraph,
        card_id: &str,
        settings: Option<&SettingsDb>,
    ) -> Result<Option<Self>, KanbanBoardError> {
        let id = crate::parse_node_id(card_id).map_err(|_| KanbanBoardError::NotACard {
            id: card_id.to_owned(),
        })?;
        let at = work.high_water().await?;
        let Some(_) = work.card_at(&id, at).await? else {
            // Preserve the distinction between a missing card and an existing non-card.
            return match work.node_version_at(&id, at).await {
                Ok(_) => Err(KanbanBoardError::NotACard {
                    id: card_id.to_owned(),
                }),
                Err(WorkError::Storage(StorageError::NodeNotFound { .. })) => Ok(None),
                Err(error) => Err(error.into()),
            };
        };
        let facts = work.card_facts_of_at(std::slice::from_ref(&id), at).await?;
        let fact = facts
            .first()
            .ok_or_else(|| corrupt(&id, "card has no compact facts at its pin"))?;
        let head = work.card_thread_head_at(&id, at).await?;
        let origin = work.node_version_at(&id, fact.first_start).await?;
        let created = BTreeMap::from([(id.clone(), origin)]);
        let mut runs = BTreeMap::new();
        for edge in head.edges_from(&id)? {
            if edge.kind != WorkEdgeKind::StepOf {
                continue;
            }
            let run = work.node_version_at(&edge.to, at).await?;
            if run.node.kind != WorkNodeKind::Run {
                return Err(corrupt(&id, "step_of does not name a run"));
            }
            let key = work
                .recipient_items_head_at(vec![edge.to.clone()], at)
                .await?
                .key(&edge.to)?
                .to_owned();
            let dto = KanbanRun {
                id: edge.to.as_str().to_owned(),
                run_id: unescape(&edge.to, &key)?,
                workflow: run.node.body,
            };
            runs.insert(edge.to, (key, dto));
        }
        // Detail owns only this card's decisions; placement belongs to the list.
        let ahead = match settings {
            Some(settings) => {
                DecisionsAhead::read_on_cards(work, &head, settings, &BTreeSet::from([id.clone()]))
                    .await?
            }
            None => DecisionsAhead::default(),
        };
        let order = BoardOrder::default();
        Ok(Some(Self {
            head,
            runs,
            created,
            order,
            ahead,
        }))
    }

    /// The board as every screen shows it: `work.db` at one write, with each
    /// decision `settings.db` already holds laid over its request
    /// ([`DecisionsAhead`]), so no read shows a decided request still asking.
    /// It writes nothing and never waits on `work.db`'s write lock.
    pub(crate) async fn read_now(
        work: &WorkGraph,
        settings: &SettingsDb,
    ) -> Result<Self, KanbanBoardError> {
        let mut view = Self::read(work).await?;
        view.ahead = DecisionsAhead::read(work, &view.head, settings).await?;
        view.ahead.reorder(&view.head, &mut view.order)?;
        Ok(view)
    }

    /// `work.db` alone, with no decision laid over it: for what is about the
    /// stored rows, never for what a screen shows.
    pub(crate) async fn read(work: &WorkGraph) -> Result<Self, KanbanBoardError> {
        let head = work.head().await?;
        // Read after the view, so every card in it has its first version here.
        let created = work.first_versions(WorkNodeKind::Card).await?;
        let order = head.board_order(&created)?;
        let runs = runs_in(&head)?;
        Ok(Self {
            head,
            runs,
            created,
            order,
            ahead: DecisionsAhead::default(),
        })
    }

    pub(crate) async fn entry(
        &self,
        card: &NodeId,
    ) -> Result<Option<BoardEntry>, KanbanBoardError> {
        view_entry(
            &self.head,
            card,
            &self.runs,
            &self.created,
            &self.order,
            &self.ahead,
        )
        .await
    }
}

/// Every run `head` holds, by node id, with its escaped key.
pub(crate) fn header_runs(
    rows: Vec<(NodeId, String, String)>,
) -> Result<Vec<KanbanRun>, KanbanBoardError> {
    #[derive(serde::Deserialize)]
    struct RunPayload {
        body: String,
    }
    rows.into_iter()
        .map(|(id, key, payload)| {
            let payload: RunPayload =
                serde_json::from_str(&payload).map_err(|e| KanbanBoardError::Corrupt {
                    id: id.to_string(),
                    reason: format!("run payload: {e}"),
                })?;
            Ok(KanbanRun {
                run_id: unescape(&id, &key)?,
                id: id.to_string(),
                workflow: payload.body,
            })
        })
        .collect()
}

fn runs_in(head: &WorkHead) -> Result<BTreeMap<NodeId, (String, KanbanRun)>, KanbanBoardError> {
    let mut runs = BTreeMap::new();
    for id in head.ids_of(WorkNodeKind::Run) {
        let key = head.key(&id)?.to_owned();
        let run = KanbanRun {
            id: id.as_str().to_owned(),
            run_id: unescape(&id, &key)?,
            workflow: head.node(&id)?.body,
        };
        runs.insert(id, (key, run));
    }
    Ok(runs)
}

/// Card `card` as the board shows it, with each decision ahead laid over it.
async fn view_entry(
    head: &WorkHead,
    card: &NodeId,
    runs: &BTreeMap<NodeId, (String, KanbanRun)>,
    created: &BTreeMap<NodeId, WorkNodeVersion>,
    order: &BoardOrder,
    ahead: &DecisionsAhead,
) -> Result<Option<BoardEntry>, KanbanBoardError> {
    let mut entry = board_entry(head, card, runs, created, order).await?;
    if let Some(entry) = entry.as_mut()
        && !ahead.is_empty()
    {
        lay_decisions(ahead, order, entry)?;
    }
    Ok(entry)
}

/// The board at one write without any card's thread: every card's compact
/// facts, "Your order" with each decision ahead laid over it, and every run.
/// A reader that shows a few cards reads only their threads
/// ([`Self::entries`]), so a board nobody changed costs no discussion text.
pub(crate) struct BoardFacts {
    pub(crate) at: Snapshot,
    /// Every card at `at`, archived ones included, in id order.
    pub(crate) facts: Vec<hylla_storage::WorkCardFacts>,
    pub(crate) order: BoardOrder,
    pub(crate) ahead: DecisionsAhead,
    pub(crate) runs: BTreeMap<NodeId, (String, KanbanRun)>,
}

impl BoardFacts {
    /// As [`BoardView::read_now`] lays decisions over the board, without
    /// reading any thread.
    pub(crate) async fn read_now(
        work: &WorkGraph,
        settings: &SettingsDb,
    ) -> Result<Self, KanbanBoardError> {
        let at = work.high_water().await?;
        let diagnostics = work.read_diagnostics();
        let facts_phase = diagnostics.as_ref().and_then(|d| d.phase("board_facts"));
        // An empty key prefix selects every card.
        let facts = work.card_facts_starting_at("", at).await?;
        drop(facts_phase);
        let _support_phase = diagnostics
            .as_ref()
            .and_then(|d| d.phase("board_decisions_order_runs"));
        // Reading the decisions asks only the pin.
        let pin = work.recipient_items_head_at(Vec::new(), at).await?;
        let ahead = DecisionsAhead::read(work, &pin, settings).await?;
        let mut order = work.board_order_from_facts_at(&facts, at).await?;
        ahead.reorder_from_facts(&facts, &mut order)?;
        let runs = runs_in(&work.runs_head_at(at).await?)?;
        Ok(Self {
            at,
            facts,
            order,
            ahead,
            runs,
        })
    }

    /// Each of `cards` as the board shows it, in the order given, reading
    /// these cards' threads alone, together, at this read's write.
    pub(crate) async fn entries(
        &self,
        work: &WorkGraph,
        cards: &[&hylla_storage::WorkCardFacts],
    ) -> Result<Vec<Option<BoardEntry>>, KanbanBoardError> {
        if cards.is_empty() {
            return Ok(Vec::new());
        }
        let diagnostics = work.read_diagnostics();
        let hydration_phase = diagnostics
            .as_ref()
            .and_then(|d| d.phase("board_thread_hydration_and_metadata"));
        let ids: Vec<NodeId> = cards.iter().map(|fact| fact.id.clone()).collect();
        let mut head = work.cards_thread_head_at(&ids, self.at).await?;
        drop(hydration_phase);
        let support_phase = diagnostics
            .as_ref()
            .and_then(|d| d.phase("board_question_words_and_versions"));
        head.prepare_card_question_words(&Sight::person(), &ids)
            .await?;
        let firsts: Vec<(NodeId, Snapshot)> = cards
            .iter()
            .map(|fact| (fact.id.clone(), fact.first_start))
            .collect();
        let created: BTreeMap<NodeId, WorkNodeVersion> = ids
            .iter()
            .cloned()
            .zip(work.node_versions_at(&firsts).await?)
            .collect();
        drop(support_phase);
        let _projection_phase = diagnostics
            .as_ref()
            .and_then(|d| d.phase("board_entry_projection"));
        let mut entries = Vec::with_capacity(ids.len());
        for id in &ids {
            entries
                .push(view_entry(&head, id, &self.runs, &created, &self.order, &self.ahead).await?);
        }
        Ok(entries)
    }

    /// Which `work.db` this is: the first version id of the earliest card it
    /// ever held, deleted or not. Deleting a card must not make every reader
    /// reload the whole board, so the earliest card still on the board will
    /// not do. Another store (a new data dir) has another. Empty while no card
    /// was ever made.
    pub(crate) async fn store_id(&self, work: &WorkGraph) -> Result<String, KanbanBoardError> {
        Ok(work
            .first_card_at(self.at)
            .await?
            .map(|first| first.node.uuid.to_string())
            .unwrap_or_default())
    }
}

/// `entry` as it reads with the decisions in `ahead`: each decided request
/// answered, and a board card's body the outcome, in the column and place the
/// answer's write gives it.
fn lay_decisions(
    ahead: &DecisionsAhead,
    order: &BoardOrder,
    entry: &mut BoardEntry,
) -> Result<(), KanbanBoardError> {
    let questions = match entry {
        BoardEntry::Run(card) => &mut card.questions,
        BoardEntry::Free(card) | BoardEntry::Archived(card) => &mut card.questions,
    };
    for question in questions {
        if !question.answers.is_empty() {
            continue;
        }
        let id = crate::parse_node_id(&question.id).map_err(|e| KanbanBoardError::Corrupt {
            id: question.id.clone(),
            reason: e.to_string(),
        })?;
        if let Some(decided) = ahead.on_question(&id) {
            question.answers.push(decided_answer(decided));
        }
    }
    let (BoardEntry::Free(card) | BoardEntry::Archived(card)) = entry else {
        return Ok(());
    };
    let id = crate::parse_node_id(&card.id).map_err(|e| KanbanBoardError::Corrupt {
        id: card.id.clone(),
        reason: e.to_string(),
    })?;
    let Some(decided) = ahead.on_card(&id) else {
        return Ok(());
    };
    card.body.clone_from(&decided.outcome);
    if let Some(column) = ahead.column_of(&id, Some(&card.column)) {
        card.column = column.to_owned();
    }
    card.position = if card.archived {
        None
    } else {
        order.position(&card.column, &id)
    };
    Ok(())
}

/// The answer `decided` will be on the board, as the board shows an answer.
fn decided_answer(decided: &DecidedAhead) -> KanbanEntry {
    KanbanEntry {
        id: decided.answer_id.as_str().to_owned(),
        kind: "answer".to_owned(),
        label: None,
        notify: Some(true),
        change: None,
        author: hylla_work::DEVELOPER.to_owned(),
        body: decided.answer.clone(),
        attachments: Vec::new(),
        to: decided.to.clone(),
        sent_at: Some(decided.decision.decided_at.clone()),
        receipts: Vec::new(),
        receipts_unavailable: false,
        settings_decision: Some(crate::dto::KanbanSettingsDecision {
            approved: decided.decision.approved,
            comment: decided.decision.comment.clone(),
            changed: decided.decision.changed,
        }),
        links: Vec::new(),
    }
}

/// A short hash of the declared columns, stable across builds, so the mark
/// moves when a column is added, renamed, relabelled or reordered.
pub(crate) fn columns_fingerprint(columns: &[KanbanColumn]) -> u64 {
    // FNV-1a: the mark only has to differ when the columns do.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |bytes: &[u8]| {
        for b in bytes {
            hash ^= u64::from(*b);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    };
    fn optional(text: Option<&str>, feed: &mut dyn FnMut(&[u8])) {
        match text {
            Some(text) => {
                feed(&[1]);
                feed(text.as_bytes());
            }
            None => feed(&[2]),
        }
        feed(&[0]);
    }
    for c in columns {
        feed(c.name.as_bytes());
        feed(&[0]);
        optional(c.label.as_deref(), &mut feed);
        feed(&c.position.to_le_bytes());
        feed(&[u8::from(c.hidden), u8::from(c.private)]);
        optional(c.colour.as_deref(), &mut feed);
    }
    hash
}

/// A short hash of the board's kinds, labels, colours and Archived lane, as
/// [`columns_fingerprint`], so the mark moves when any of them changes.
pub(crate) fn looks_fingerprint(looks: &BoardLooks) -> u64 {
    let mut names = vec![if looks.archived_lane_shown {
        "lane:shown".to_owned()
    } else {
        "lane:hidden".to_owned()
    }];
    // Only the switched-on view adds a name, so a board as shipped keeps the
    // fingerprint every reader already holds.
    if looks.sub_cards_separate {
        names.push("sub_cards:separate".to_owned());
    }
    for (what, tags) in [("kind", &looks.card_kinds), ("label", &looks.entry_labels)] {
        for t in tags {
            names.push(format!(
                "{what}\u{1}{}\u{1}{}\u{1}{}",
                t.name,
                t.label.as_deref().unwrap_or("\u{2}"),
                t.colour.as_deref().unwrap_or("\u{2}")
            ));
        }
    }
    names.extend(looks.colours.iter().map(|c| format!("colour\u{1}{c}")));
    names_fingerprint(&names)
}

/// A short hash of a list of names, stable across builds, as
/// [`columns_fingerprint`].
pub(crate) fn names_fingerprint(names: &[String]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for name in names {
        for b in name.as_bytes().iter().chain(&[0]) {
            hash ^= u64::from(*b);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    hash
}

/// What a reader polls instead of the board: it changes whenever a board read
/// would return something different, without reading card threads.
///
/// # Errors
/// A settings or storage failure.
pub async fn kanban_board_mark(
    work: &WorkGraph,
    settings: &SettingsDb,
) -> Result<KanbanBoardMark, KanbanBoardError> {
    let columns = declared_columns(settings).await?;
    // The board read carries the default recipients and the board's own
    // declarations too, so a change to them must move the mark as a column
    // change does.
    let recipients = default_recipients(settings).await?;
    let people = board_people(settings).await?;
    let aliases: Vec<String> = people
        .aliases
        .iter()
        .flat_map(|(alias, to)| [alias.clone(), to.clone()])
        .collect();
    let looks = board_looks(settings).await?;
    // A decision shows on the board before `work.db` holds its answer, so a
    // decision recorded moves the mark as a write does.
    let (decisions, newest) = settings.settings_decisions_mark().await?;
    let (written, metadata_revision) = work.board_metadata_mark().await?;
    let embedding_revision = settings
        .setting_get("board.write_embedding_revision")
        .await?
        .map(|entry| serde_json::from_value::<String>(entry.value))
        .transpose()
        .map_err(hylla_settings::SettingsError::from)?;
    Ok(KanbanBoardMark {
        embedding_revision: embedding_revision.clone(),
        mark: format!(
            "{}:{:016x}:{:016x}:{:016x}:{:016x}:{:016x}:{:016x}:{decisions}.{newest}:m{metadata_revision}:{}",
            write_number(written),
            columns_fingerprint(&columns),
            names_fingerprint(&recipients),
            names_fingerprint(&people.participants),
            names_fingerprint(&people.sessions),
            names_fingerprint(&aliases),
            looks_fingerprint(&looks),
            embedding_revision.as_deref().unwrap_or_default()
        ),
    })
}

/// The caller can name only exposed items, never a recipient or receipt stage.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CardViewedRequest {
    /// The open card.
    pub card_id: String,
    /// Items whose bodies were exposed.
    pub item_ids: Vec<String>,
}

/// Items acknowledged for the trusted person.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct CardViewedOutcome {
    /// Includes already received items; their first timestamp is unchanged.
    pub received: Vec<String>,
}

/// Records a human view without changing the board's graph clock.
///
/// # Errors
/// Invalid batches are refused as a whole without disclosing foreign item details.
pub async fn kanban_card_viewed(
    work: &WorkGraph,
    request: &CardViewedRequest,
    person: &Author,
) -> Result<CardViewedOutcome, KanbanBoardError> {
    let refused = || KanbanBoardError::Corrupt {
        id: String::new(),
        reason: "Those items cannot be marked received.".into(),
    };
    let card = crate::parse_node_id(&request.card_id).map_err(|_| refused())?;
    let items = request
        .item_ids
        .iter()
        .map(|id| crate::parse_node_id(id).map_err(|_| refused()))
        .collect::<Result<Vec<_>, _>>()?;
    let received = work.record_person_viewed(&card, &items, person).await?;
    Ok(CardViewedOutcome {
        received: received.into_iter().map(|id| id.to_string()).collect(),
    })
}

/// Resolves addressing from trusted settings, never from the view request.
///
/// # Errors
/// Invalid settings or batches fail before any receipt is written.
pub async fn kanban_card_viewed_now(
    work: &WorkGraph,
    settings: &SettingsDb,
    request: &CardViewedRequest,
    person: &Author,
) -> Result<CardViewedOutcome, KanbanBoardError> {
    let names = settings.board_names().await?;
    let accepted = names.all_names_of(person.as_str());
    let mut current = Author::new(names.current(person.as_str()))?;
    if let Some(id) = names.id_of(person.as_str()).or_else(|| person.id()) {
        current = current.with_id(id);
    }
    let refused = || KanbanBoardError::Corrupt {
        id: String::new(),
        reason: "Those items cannot be marked received.".into(),
    };
    let card = crate::parse_node_id(&request.card_id).map_err(|_| refused())?;
    let items = request
        .item_ids
        .iter()
        .map(|id| crate::parse_node_id(id).map_err(|_| refused()))
        .collect::<Result<Vec<_>, _>>()?;
    let received = work
        .record_person_viewed_as(&card, &items, &current, &accepted)
        .await?;
    Ok(CardViewedOutcome {
        received: received.into_iter().map(|id| id.to_string()).collect(),
    })
}

/// One card as the board shows it, for a reader holding that card open. An
/// archived card is read as the Archived lane shows it, flagged `archived`,
/// so a reader holding it open, or opening it from that lane, still has it.
/// Both halves are empty when the card is deleted or was never made.
///
/// # Errors
/// An id that does not name a card, or as [`kanban_board`].
pub async fn kanban_card(
    work: &WorkGraph,
    card_id: &str,
) -> Result<KanbanCardRead, KanbanBoardError> {
    // Refused before the read, as it always was.
    crate::parse_node_id(card_id).map_err(|_| KanbanBoardError::NotACard {
        id: card_id.to_owned(),
    })?;
    match BoardView::read_card(work, card_id, None).await? {
        Some(view) => card_in(&view, card_id).await,
        None => Ok(KanbanCardRead {
            embedding_warnings: Vec::new(),
            card: None,
            free_card: None,
        }),
    }
}

/// Card `card_id` as `view` shows it, as [`kanban_card`] says.
async fn card_in(view: &BoardView, card_id: &str) -> Result<KanbanCardRead, KanbanBoardError> {
    let not_a_card = || KanbanBoardError::NotACard {
        id: card_id.to_owned(),
    };
    let id = crate::parse_node_id(card_id).map_err(|_| not_a_card())?;
    let mut read = KanbanCardRead {
        embedding_warnings: Vec::new(),
        card: None,
        free_card: None,
    };
    match view.head.node(&id) {
        Ok(node) if node.kind == WorkNodeKind::Card => {}
        Ok(_) => return Err(not_a_card()),
        Err(WorkError::Storage(StorageError::NodeNotFound { .. })) => return Ok(read),
        Err(other) => return Err(other.into()),
    }
    match view.entry(&id).await? {
        Some(BoardEntry::Run(card)) => read.card = Some(card),
        Some(BoardEntry::Free(card) | BoardEntry::Archived(card)) => read.free_card = Some(card),
        None => {}
    }
    Ok(read)
}

/// Everyone who has written on the card `card_id`, as [`card_writers`] names
/// them, on the board or not: an archived card keeps its thread, and its
/// questions still take a reply that may go to whoever asked. Empty when the
/// id names nothing.
///
/// # Errors
/// An id that does not name a card, or as [`kanban_board`].
pub(crate) async fn card_writers_of(
    work: &WorkGraph,
    card_id: &str,
) -> Result<Vec<String>, KanbanBoardError> {
    let not_a_card = || KanbanBoardError::NotACard {
        id: card_id.to_owned(),
    };
    let id = crate::parse_node_id(card_id).map_err(|_| not_a_card())?;
    // Every write checks its recipients here, so it reads this card's rows
    // alone: a whole-board read would make each send slower as the board grows.
    let at = work.high_water().await?;
    let fact = work
        .card_facts_of_at(std::slice::from_ref(&id), at)
        .await?
        .into_iter()
        .next();
    let Some(fact) = fact else {
        return match work.node(&id).await {
            Ok(_) => Err(not_a_card()),
            Err(WorkError::Storage(StorageError::NodeNotFound { .. })) => Ok(Vec::new()),
            Err(other) => Err(other.into()),
        };
    };
    // HEAD's author is whoever last moved or archived the card; its first
    // version's made it, as the board read names its maker.
    let maker = work
        .card_at(&id, fact.first_start)
        .await?
        .ok_or_else(|| corrupt(&id, "card at HEAD has no first version"))?
        .node
        .author
        .as_str()
        .to_owned();
    let head = work.card_thread_head_at(&id, at).await?;
    let thread = card_thread(&head, &id).await?;
    Ok(card_writers(
        &maker,
        &thread.comments,
        &thread.questions,
        &thread.outcomes,
    ))
}

/// Why a delete was refused. Each names what it refused; none closes anything.
#[derive(Debug, thiserror::Error)]
pub enum CardDeleteError {
    /// The id names no open card in `work.db`.
    #[error("no card {card_id:?} in work.db")]
    UnknownCard {
        /// The id as given.
        card_id: String,
    },
    /// A run's card is the run's own projection; only a board card is deleted.
    #[error("card {card_id:?} belongs to a workflow run and cannot be deleted")]
    NotABoardCard {
        /// The id as given.
        card_id: String,
    },
    /// Something outside the card's thread points at it or its thread.
    #[error("Still linked from {}. Delete those first.", names.join(", "))]
    StillReferenced {
        /// The node the delete would close.
        node: String,
        /// The nodes pointing at it, by id.
        by: Vec<String>,
        /// The same nodes as a person reads them, in `by`'s order.
        names: Vec<String>,
    },
    /// The card or its thread changed since it was read. Said to the person
    /// in plain words: what changed, when the board can say it exactly; that
    /// nothing was lost; and that deleting again takes the card as it stands
    /// now. `what` keeps the change as the work graph said it.
    #[error("{}", delete_drift_words(what))]
    Drift {
        /// The id as given.
        card_id: String,
        /// What changed since it was read, in words.
        what: String,
    },
    /// Work-graph failure.
    #[error(transparent)]
    Work(WorkError),
}

/// A refused delete as the person reads it: no id, no "writer", and the
/// change named when the work graph names it exactly.
fn delete_drift_words(what: &str) -> String {
    let changed = hylla_work::drift_change(what)
        .map(|change| format!(" (someone {change})"))
        .unwrap_or_default();
    format!(
        "This card changed while it was being deleted{changed}, so it is still here. Nothing \
         was lost. Delete it again."
    )
}

/// Deletes the board card `card_id` with its whole thread:
/// no board read returns them afterwards, and their history stays readable at
/// earlier snapshots.
///
/// `card_version` is the card version the caller showed and `thread` every
/// thread node id it showed — questions, their answers, comments, outcomes. A
/// card or thread that differs is refused as [`CardDeleteError::Drift`], so
/// nothing is deleted that the person deleting never saw.
///
/// # Errors
/// [`CardDeleteError`] naming the refusal, or a work-graph failure.
pub async fn kanban_card_delete(
    work: &WorkGraph,
    card_id: &str,
    card_version: &str,
    thread: &[String],
) -> Result<CardDeleteOutcome, CardDeleteError> {
    let deleted = shown_card_deleted(work, card_id, card_version, thread).await?;
    Ok(delete_outcome(&deleted, None))
}

/// [`kanban_card_delete`] as a host runs it: what the delete stopped is settled
/// on the queue too, and a failure of that is said, with the delete standing.
///
/// # Errors
/// As [`kanban_card_delete`].
pub async fn kanban_card_delete_settled(
    work: &WorkGraph,
    settings: &SettingsDb,
    card_id: &str,
    card_version: &str,
    thread: &[String],
) -> Result<CardDeleteOutcome, CardDeleteError> {
    let deleted = shown_card_deleted(work, card_id, card_version, thread).await?;
    let failed = hylla_work::Board::new(work, settings)
        .release_deleted(&deleted)
        .await
        .err()
        .map(|e| e.to_string());
    Ok(delete_outcome(&deleted, failed))
}

fn delete_outcome(
    deleted: &hylla_work::CardDeletion,
    queue_push_failed: Option<String>,
) -> CardDeleteOutcome {
    CardDeleteOutcome {
        card_id: deleted.card.as_str().to_owned(),
        nodes_closed: deleted.nodes.len(),
        assignments_left: deleted
            .assignments_left
            .iter()
            .map(ToString::to_string)
            .collect(),
        queue_push_failed,
    }
}

async fn shown_card_deleted(
    work: &WorkGraph,
    card_id: &str,
    card_version: &str,
    thread: &[String],
) -> Result<hylla_work::CardDeletion, CardDeleteError> {
    let unknown = || CardDeleteError::UnknownCard {
        card_id: card_id.to_owned(),
    };
    let drift = |what: &str| CardDeleteError::Drift {
        card_id: card_id.to_owned(),
        what: what.to_owned(),
    };
    let id = crate::parse_node_id(card_id).map_err(|_| unknown())?;
    match work.node(&id).await {
        Ok(node) if node.kind == WorkNodeKind::Card => {}
        Ok(_) | Err(WorkError::Storage(StorageError::NodeNotFound { .. })) => {
            return Err(unknown());
        }
        Err(other) => return Err(CardDeleteError::Work(other)),
    }
    // The write is anchored on this read, so a card that is still the version
    // the caller showed here is the one that goes.
    let card = match work.as_shown(&id, card_version).await {
        Ok(card) => card,
        Err(WorkError::Drift { what, .. }) => return Err(drift(&what)),
        // The person never typed a version, so a wrong one reads as a card that changed.
        Err(unknown @ WorkError::UnknownVersion { .. }) => {
            return Err(drift(&unknown.to_string()));
        }
        Err(other) => return Err(CardDeleteError::Work(other)),
    };
    // An id that does not parse names nothing in the thread, so the thread
    // the caller saw cannot be the one there now.
    let mut shown = BTreeSet::new();
    for id in thread {
        let parsed = crate::parse_node_id(id)
            .map_err(|_| drift(&format!("{id:?} is no entry of its thread")))?;
        if !shown.insert(parsed) {
            return Err(drift("the thread given names one entry twice"));
        }
    }
    match work.delete_card_seen(&card, &shown).await {
        Ok(deleted) => Ok(deleted),
        Err(WorkError::NotABoardCard { .. }) => Err(CardDeleteError::NotABoardCard {
            card_id: card_id.to_owned(),
        }),
        Err(WorkError::StillReferenced { node, by }) => {
            let mut names = Vec::with_capacity(by.len());
            for id in &by {
                // A referrer gone since the refusal makes the refusal stale.
                names.push(referrer_name(work, id).await?.ok_or_else(|| {
                    drift(&format!("{id} stopped pointing at it while it was read"))
                })?);
            }
            Err(CardDeleteError::StillReferenced {
                node: node.as_str().to_owned(),
                by: by.iter().map(|b| b.as_str().to_owned()).collect(),
                names,
            })
        }
        Err(WorkError::Drift { what, .. }) => Err(drift(&what)),
        // The person never typed the thread, so a wrong one reads as one that changed.
        Err(WorkError::ThreadNotAsRead) => Err(drift(&hylla_work::thread_changed_what())),
        Err(other) => Err(CardDeleteError::Work(other)),
    }
}

/// Why a move or an archive was refused. Each names what it refused; none
/// writes anything.
#[derive(Debug, thiserror::Error)]
pub enum CardChangeError {
    /// The id names no open card in `work.db`.
    #[error("no card {card_id:?} in work.db")]
    UnknownCard {
        /// The id as given.
        card_id: String,
    },
    /// A run's card is the run's own projection; only a board card is moved
    /// or archived.
    #[error("card {card_id:?} belongs to a workflow run and cannot be moved or archived")]
    NotABoardCard {
        /// The id as given.
        card_id: String,
    },
    /// The column asked for is not one the board declares.
    #[error("{column:?} is not a column on this board")]
    UndeclaredColumn {
        /// The column as given.
        column: String,
    },
    /// The column is still declared, but a removal marked it: one running,
    /// or one that stopped before it finished.
    #[error("{}", WorkError::ColumnGoing { column: column.clone() })]
    ColumnGoing {
        /// The column as given.
        column: String,
    },
    /// The card, or an order it is in, changed since it was read.
    #[error("{what}, so card {card_id:?} was not changed; reload and try again")]
    Drift {
        /// The id as given.
        card_id: String,
        /// What changed since it was read, in words: the card's column, pin,
        /// style or text, or a column's order.
        what: String,
    },
    /// A column, colour, card kind or entry label the board does not
    /// declare, or one named badly. Lists what the board declares.
    #[error(transparent)]
    Declaration(SettingsError),
    /// A column still holding cards was asked to go.
    #[error("{column} still holds {}. Move or archive and delete them first.", cards.join(", "))]
    ColumnNotEmpty {
        /// The column as the board shows it.
        column: String,
        /// Each card still in it, by title.
        cards: Vec<String>,
    },
    /// A title or text refused by its declared limit or shape.
    #[error(transparent)]
    Refused(WorkError),
    /// A card put under itself, under one of its own sub-cards, or under a
    /// card that is not on the board, in the person's words.
    #[error("{why} Nothing was changed.")]
    ParentRefused {
        /// Why, as the person reads it.
        why: &'static str,
    },
    /// A link the new text makes was refused; nothing was changed.
    #[error(transparent)]
    Link(Box<crate::card_write::CardWriteError>),
    /// A name the card's recipients were changed to was refused; nothing
    /// was changed.
    #[error(transparent)]
    Recipients(crate::card_write::RecipientError),
    /// The card's recipients were changed in the same edit as its title,
    /// text or links; each needs its own line in the thread.
    #[error(
        "Change who the card goes to on its own, not with its title, text or links. Nothing was changed."
    )]
    RecipientsWithText,
    /// Who may edit the card was changed in the same edit as anything else;
    /// each needs its own line in the thread.
    #[error(
        "Change who may edit the card on its own, not with its title, text, links or recipients. Nothing was changed."
    )]
    EditorsWithOther,
    /// Reading the declared columns failed.
    #[error(transparent)]
    Board(KanbanBoardError),
    /// Work-graph failure.
    #[error(transparent)]
    Work(WorkError),
    /// A change that needs the person's approval lacked it. The person's own
    /// surfaces never ask for one; only an agent's change does.
    #[error(transparent)]
    NotApproved(Box<hylla_work::BoardControlError>),
    /// A draft that names no one asked to leave Drafts, someone the card does
    /// not allow asked to change its title or text, or its editors were
    /// named by someone other than its author. Said in the person's words;
    /// nothing was changed.
    #[error(transparent)]
    NotAllowed(Box<hylla_work::BoardControlError>),
    /// The session asked to be taken off the board is connected now. Taken
    /// off, its next sign of life would put it back under a new id, so one
    /// session would write under two. Said short, as the person reads it
    /// under the list; who holds the name rides in `holder`.
    #[error("{name} is connected now, so it stays on the list. Close that session first.")]
    SessionConnected {
        /// The session's name.
        name: String,
        /// Who holds its name, when it said.
        holder: Option<hylla_settings::BoardNameHolder>,
    },
    /// No session on the board goes by the name, as when a list read before
    /// it was taken off offers it again.
    #[error("No session called {name} is on the list now. It may have been taken off already.")]
    NoSuchSession {
        /// The name as given.
        name: String,
    },
    /// Whether the session is connected could not be told.
    #[error("could not tell whether {name} is connected: {source}")]
    SessionUnknown {
        /// The session's name.
        name: String,
        /// Why.
        #[source]
        source: hylla_settings::BoardNameClaimError,
    },
}

impl From<KanbanBoardError> for CardChangeError {
    fn from(e: KanbanBoardError) -> Self {
        Self::Board(e)
    }
}

impl From<crate::card_write::RecipientError> for CardChangeError {
    fn from(e: crate::card_write::RecipientError) -> Self {
        Self::Recipients(e)
    }
}

impl CardChangeError {
    /// The refusal of a board change on `card_id`.
    pub(crate) fn of(card_id: &str, e: hylla_work::BoardControlError) -> Self {
        use hylla_work::BoardControlError as B;
        match e {
            B::Work(w) => match *w {
                w @ (WorkError::Link(_)
                | WorkError::UnknownRef { .. }
                | WorkError::InvalidRef { .. }) => {
                    Self::Link(Box::new(crate::card_write::CardWriteError::Work(w)))
                }
                w @ (WorkError::EmptyTitle
                | WorkError::BadTitle { .. }
                | WorkError::TooLong { .. }
                | WorkError::EmptyBody { .. }
                | WorkError::BadTag { .. }) => Self::Refused(w),
                WorkError::SelfParent { .. } => Self::ParentRefused {
                    why: "A card cannot go under itself.",
                },
                WorkError::ParentLoop => Self::ParentRefused {
                    why: "That card is already under this one, so this would make a loop.",
                },
                WorkError::UnknownParent { .. } | WorkError::WrongKind { .. } => {
                    Self::ParentRefused { why: PARENT_GONE }
                }
                WorkError::NotABoardCard { id } if id.as_str() != card_id => Self::ParentRefused {
                    why: "A card can only go under a card on the board.",
                },
                other => change_refused(card_id, other),
            },
            B::Settings(s) => match *s {
                s @ (SettingsError::UnknownBoardDeclaration { .. }
                | SettingsError::InvalidBoardDeclaration { .. }
                | SettingsError::BoardDeclarationInUse { .. }) => Self::Declaration(s),
                other => Self::Board(KanbanBoardError::Settings(other)),
            },
            B::ColumnNotEmpty { column, cards, .. } => Self::ColumnNotEmpty { column, cards },
            other @ (B::NotApproved { .. } | B::ApprovalUsed { .. }) => {
                Self::NotApproved(Box::new(other))
            }
            other
            @ (B::NoRecipients { .. } | B::NotTheAuthor { .. } | B::EditorsRefused { .. }) => {
                Self::NotAllowed(Box::new(other))
            }
        }
    }
}

/// Why a re-parent is refused when the parent named is not a card on the
/// board, as the person reads it.
pub(crate) const PARENT_GONE: &str = "That card is not on the board any more.";

/// The card `card_id` at HEAD, refused unless it is the version the caller
/// showed.
pub(crate) async fn shown_card(
    work: &WorkGraph,
    card_id: &str,
    card_version: &str,
) -> Result<WorkNode, CardChangeError> {
    let unknown = || CardChangeError::UnknownCard {
        card_id: card_id.to_owned(),
    };
    let id = crate::parse_node_id(card_id).map_err(|_| unknown())?;
    match work.node(&id).await {
        Ok(node) if node.kind == WorkNodeKind::Card => {}
        Ok(_) | Err(WorkError::Storage(StorageError::NodeNotFound { .. })) => {
            return Err(unknown());
        }
        Err(other) => return Err(CardChangeError::Work(other)),
    }
    work.as_shown(&id, card_version)
        .await
        .map_err(|e| change_refused(card_id, e))
}

pub(crate) fn change_refused(card_id: &str, e: WorkError) -> CardChangeError {
    match e {
        WorkError::NotABoardCard { .. } => CardChangeError::NotABoardCard {
            card_id: card_id.to_owned(),
        },
        WorkError::Drift { what, .. } => CardChangeError::Drift {
            card_id: card_id.to_owned(),
            what,
        },
        // The person never typed a version, so a wrong one reads as a card that changed.
        unknown @ WorkError::UnknownVersion { .. } => CardChangeError::Drift {
            card_id: card_id.to_owned(),
            what: unknown.to_string(),
        },
        WorkError::ColumnGoing { column } => CardChangeError::ColumnGoing { column },
        other => CardChangeError::Work(other),
    }
}

pub(crate) async fn changed(work: &WorkGraph, card: &WorkNode) -> CardChangeOutcome {
    CardChangeOutcome {
        embedding: crate::card_write::write_embedding_status(work, card).await,
        card_id: card.id.as_str().to_owned(),
        version: card.uuid.to_string(),
        column: card.column.clone().unwrap_or_default(),
        archived: card.archived,
        pinned: card.pinned,
        title: card.title.clone(),
        kind: card.card_kind.clone(),
        colour: card.colour.clone(),
        queue_push_failed: None,
    }
}

/// Moves the board card `card_id` to the declared column `column`, at
/// `position` in its "Your order" when given, as `by`; the card's own column
/// with a position reorders it there. `card_version` is the version the
/// person was shown; a card changed since is refused as
/// [`CardChangeError::Drift`]. A move to where the card already is writes
/// nothing; any other writes a line in the card's thread.
///
/// # Errors
/// [`CardChangeError`] naming the refusal, or a work-graph failure.
pub async fn kanban_card_move(
    work: &WorkGraph,
    settings: &SettingsDb,
    card_id: &str,
    card_version: &str,
    column: &str,
    position: Option<usize>,
    by: hylla_work::Author,
) -> Result<CardMoveOutcome, CardChangeError> {
    let declared = declared_columns(settings)
        .await
        .map_err(CardChangeError::Board)?;
    if !declared.iter().any(|c| c.name == column) {
        return Err(CardChangeError::UndeclaredColumn {
            column: column.to_owned(),
        });
    }
    let card = shown_card(work, card_id, card_version).await?;
    let moved = hylla_work::Board::new(work, settings)
        .place_outcome(&card, &by, column, position)
        .await
        .map_err(|e| CardChangeError::of(card_id, e))?;
    Ok(CardMoveOutcome {
        card: CardChangeOutcome {
            queue_push_failed: moved.queue_push_failed,
            ..changed(work, &moved.card).await
        },
        actor: moved.actor.as_str().to_owned(),
        changed: moved.changed,
    })
}

/// Takes the board card `card_id` off the board into the Archived lane, as
/// `by`, or with `archived` false restores it to its column (DL-574 item 1).
/// Nothing on it is deleted, and every version stays readable.
/// `card_version` is the version the person was shown; a card changed since
/// is refused as [`CardChangeError::Drift`].
///
/// # Errors
/// [`CardChangeError`] naming the refusal, or a work-graph failure.
pub async fn kanban_card_archive(
    work: &WorkGraph,
    settings: &SettingsDb,
    card_id: &str,
    card_version: &str,
    archived: bool,
    by: hylla_work::Author,
) -> Result<CardChangeOutcome, CardChangeError> {
    let card = shown_card(work, card_id, card_version).await?;
    let written = hylla_work::Board::new(work, settings)
        .archive_outcome(&card, &by, archived)
        .await
        .map_err(|e| CardChangeError::of(card_id, e))?;
    Ok(CardChangeOutcome {
        queue_push_failed: written.queue_push_failed,
        ..changed(work, &written.card).await
    })
}

/// How a refusal names a node that points at a card, so a person can find it:
/// a card by its title, marked when archived since the board hides it; a
/// question by its headline; anything else by its kind; and a thread node
/// with the card it hangs on. `None` when the node is gone.
async fn referrer_name(work: &WorkGraph, id: &NodeId) -> Result<Option<String>, CardDeleteError> {
    let Some(node) = open_node(work, id).await? else {
        return Ok(None);
    };
    let what = match (node.kind, headline(&node)) {
        (WorkNodeKind::Card, Some(title)) if node.archived => {
            format!("the archived card “{title}”")
        }
        (WorkNodeKind::Card, Some(title)) => format!("the card “{title}”"),
        (WorkNodeKind::Question, Some(line)) => format!("the question “{line}”"),
        (kind, _) => item_word(kind),
    };
    if node.kind == WorkNodeKind::Card {
        return Ok(Some(what));
    }
    let on = work
        .edges_from(id)
        .await
        .map_err(CardDeleteError::Work)?
        .into_iter()
        .find(|e| e.kind == WorkEdgeKind::On);
    let Some(on) = on else {
        return Ok(Some(what));
    };
    let Some(card) = open_node(work, &on.to).await? else {
        return Ok(None);
    };
    Ok(Some(match headline(&card) {
        Some(title) if card.archived => format!("{what} on the archived card “{title}”"),
        Some(title) => format!("{what} on the card “{title}”"),
        None => what,
    }))
}

/// A node named by what it is, in the board's own word and the article that
/// word takes: an answer is a reply on the board.
fn item_word(kind: WorkNodeKind) -> String {
    let word = match kind {
        WorkNodeKind::Answer => "reply",
        other => other.as_str().trim_start_matches("work."),
    };
    let an = word.starts_with(['a', 'e', 'i', 'o', 'u']);
    format!("{} {word}", if an { "an" } else { "a" })
}

/// How the board shows a node's name: a card's title as written, since the
/// board shows it raw; a thread item's first line as plain words, since a
/// refusal cannot render its Markdown and a link in it is said by its label.
fn headline(node: &WorkNode) -> Option<String> {
    let title = node.title.as_deref().filter(|t| !t.trim().is_empty());
    match (node.kind, title) {
        (WorkNodeKind::Card, Some(title)) => Some(title.to_owned()),
        (_, Some(title)) => Some(hylla_work::plain_words(title)),
        (_, None) => node.body.lines().next().map(hylla_work::plain_words),
    }
}

/// `id` at HEAD, or `None` when it has no open row.
async fn open_node(work: &WorkGraph, id: &NodeId) -> Result<Option<WorkNode>, CardDeleteError> {
    match work.node(id).await {
        Ok(node) => Ok(Some(node)),
        Err(WorkError::Storage(StorageError::NodeNotFound { .. })) => Ok(None),
        Err(other) => Err(CardDeleteError::Work(other)),
    }
}

#[cfg(test)]
#[path = "work_board_legacy.rs"]
mod legacy;

#[cfg(test)]
#[path = "work_board_scale.rs"]
pub(crate) mod scale;

#[cfg(test)]
mod tests {
    use hylla_model::{ArtifactRef, Node, Scope};
    use hylla_storage_sqlite::SqliteStorage;
    use hylla_work::{Author, NewWorkNode};
    use pretty_assertions::assert_eq;

    use super::*;

    async fn conditional_fixture() -> (WorkGraph, SettingsDb, SqliteStorage, WorkNode) {
        let settings = SettingsDb::open_in_memory().await.unwrap();
        let storage = SqliteStorage::open_in_memory()
            .await
            .unwrap()
            .with_board_header_settings(settings.board_header_participant())
            .unwrap();
        let work = WorkGraph::from_storage(std::sync::Arc::new(storage.clone()))
            .await
            .unwrap();
        let columns = hylla_work::board_columns(&settings)
            .await
            .unwrap()
            .declared()
            .unwrap();
        let mut new = free_card("conditional");
        new.column = "running".into();
        let card = work.create_card(new, &columns).await.unwrap();
        (work, settings, storage, card)
    }

    async fn conditional(
        work: &WorkGraph,
        settings: &SettingsDb,
        id: &NodeId,
        token: Option<String>,
    ) -> crate::dto::KanbanCardDetailResponse {
        kanban_card_detail(
            work,
            settings,
            &crate::dto::KanbanCardDetailRequest {
                id: id.to_string(),
                if_none_match: token,
            },
        )
        .await
        .unwrap()
    }

    fn fresh_token(response: crate::dto::KanbanCardDetailResponse) -> String {
        match response {
            crate::dto::KanbanCardDetailResponse::Fresh { token, .. } => token,
            other => panic!("expected fresh detail, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn conditional_match_reads_no_payload_and_missing_stays_distinct() {
        use crate::dto::KanbanCardDetailResponse as R;
        let (work, settings, storage, card) = conditional_fixture().await;
        let token = fresh_token(conditional(&work, &settings, &card.id, None).await);
        let before = storage.reader_payload_row_count();
        assert!(matches!(
            conditional(&work, &settings, &card.id, Some(token)).await,
            R::Unchanged { .. }
        ));
        assert_eq!(storage.reader_payload_row_count(), before);
        let missing = work.id_for(WorkNodeKind::Card, "missing-detail").unwrap();
        assert_eq!(
            conditional(&work, &settings, &missing, None).await,
            R::Missing
        );
        assert!(
            kanban_card_detail(
                &work,
                &settings,
                &crate::dto::KanbanCardDetailRequest {
                    id: work
                        .id_for(WorkNodeKind::Comment, "not-card")
                        .unwrap()
                        .to_string(),
                    if_none_match: None,
                }
            )
            .await
            .is_err()
        );
        work.delete_card_seen(&card, &BTreeSet::new())
            .await
            .unwrap();
        assert_eq!(
            conditional(&work, &settings, &card.id, None).await,
            R::Missing
        );
    }

    #[tokio::test]
    async fn conditional_comment_refreshes_same_card_uuid_without_other_payloads() {
        let (work, settings, storage, card) = conditional_fixture().await;
        let token = fresh_token(conditional(&work, &settings, &card.id, None).await);
        work.create(
            node(WorkNodeKind::Comment, "conditional-comment", "new words"),
            &[(WorkEdgeKind::On, card.id.clone())],
        )
        .await
        .unwrap();
        let changed =
            fresh_token(conditional(&work, &settings, &card.id, Some(token.clone())).await);
        assert_ne!(changed, token);
        let first = storage.reader_payload_row_count();
        let _ = conditional(&work, &settings, &card.id, None).await;
        let selected_cost = storage.reader_payload_row_count() - first;
        // A separate card is not allowed to change the selected detail's payload cost.
        let columns = hylla_work::board_columns(&settings)
            .await
            .unwrap()
            .declared()
            .unwrap();
        let mut new = free_card("unrelated-detail");
        new.column = "running".into();
        work.create_card(new, &columns).await.unwrap();
        let before = storage.reader_payload_row_count();
        let _ = conditional(&work, &settings, &card.id, Some(token)).await;
        assert_eq!(
            storage.reader_payload_row_count() - before,
            selected_cost,
            "another card must not hydrate"
        );
        assert_eq!(work.node(&card.id).await.unwrap().uuid, card.uuid);
    }

    #[tokio::test]
    async fn conditional_receipt_stage_invalidates_without_graph_or_count_change() {
        use hylla_storage::{WorkReceiptMetadata, WorkReceiptStage};
        let (work, settings, storage, card) = conditional_fixture().await;
        let token = fresh_token(conditional(&work, &settings, &card.id, None).await);
        let pin = work.high_water().await.unwrap();
        let before = work.board_header_capture(&card.id).await.unwrap();
        let part = |s: &str| {
            s.replace('%', "%25")
                .replace('/', "%2F")
                .replace('.', "%2E")
        };
        let id: NodeId = serde_json::from_value(serde_json::Value::String(format!(
            "hylla.work@main/receipt/{}.board-test.delivered",
            part(card.id.as_str())
        )))
        .unwrap();
        let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").unwrap());
        storage
            .write_work_receipt_metadata(
                &scope,
                &[WorkReceiptMetadata {
                    id,
                    uuid: "00000000-0000-4000-8000-000000000001".into(),
                    item: card.id.clone(),
                    recipient: "board-test".into(),
                    stage: WorkReceiptStage::Delivered,
                    author_id: None,
                    at: "2026-11-08T00:00:00Z".into(),
                }],
            )
            .await
            .unwrap();
        assert_eq!(work.high_water().await.unwrap(), pin);
        let after = work.board_header_capture(&card.id).await.unwrap();
        assert_eq!(
            before.header.as_ref().unwrap().unreceived_count,
            after.header.as_ref().unwrap().unreceived_count
        );
        assert_ne!(
            fresh_token(conditional(&work, &settings, &card.id, Some(token.clone())).await),
            token
        );
    }

    #[tokio::test]
    async fn conditional_settings_decision_transition_invalidates_without_graph_write() {
        use hylla_settings::{RowChange, SettingsChangeSet, SettingsDecision, SqlValue};
        let (work, settings, _, card) = conditional_fixture().await;
        let mut cascade = hylla_config::Cascade::new();
        cascade
            .push(hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).unwrap());
        let limits = hylla_work::WorkLimits::resolve(&cascade).unwrap();
        let changes = SettingsChangeSet {
            rows: vec![RowChange {
                table: "settings".into(),
                key: BTreeMap::from([("key".into(), SqlValue::Text("conditional.example".into()))]),
                before: None,
                after: Some(BTreeMap::from([
                    ("key".into(), SqlValue::Text("conditional.example".into())),
                    ("value".into(), SqlValue::Text("true".into())),
                ])),
            }],
        };
        let question = work
            .ask_settings(
                &card.id,
                hylla_work::NewQuestion {
                    key: "conditional-request".into(),
                    author: Author::new("board-test").unwrap(),
                    title: "Change setting?".into(),
                    body: "Please decide".into(),
                    refs: Vec::new(),
                    to: Vec::new(),
                    terminal: None,
                },
                hylla_work::AskedChange {
                    reason: None,
                    calls: Vec::new(),
                    changes: changes.clone(),
                },
                &limits,
            )
            .await
            .unwrap();
        let token = fresh_token(conditional(&work, &settings, &card.id, None).await);
        let pin = work.high_water().await.unwrap();
        settings
            .settings_request_decide(
                question.id.as_str(),
                SettingsDecision::Deny {
                    comment: Some("Keep it".into()),
                },
                &changes,
            )
            .await
            .unwrap();
        assert_eq!(work.high_water().await.unwrap(), pin);
        let response = conditional(&work, &settings, &card.id, Some(token.clone())).await;
        match response {
            crate::dto::KanbanCardDetailResponse::Fresh {
                token: next,
                detail,
            } => {
                assert_ne!(next, token);
                let question = &detail.free_card.unwrap().questions[0];
                assert_eq!(question.answers.len(), 1);
                assert_eq!(
                    question.answers[0]
                        .settings_decision
                        .as_ref()
                        .unwrap()
                        .approved,
                    false
                );
            }
            other => panic!("decision must refresh: {other:?}"),
        }
    }

    /// A refusal names an item in the board's word, with the article it takes.
    #[test]
    fn an_item_is_named_in_the_boards_word_with_its_article() {
        assert_eq!(item_word(WorkNodeKind::Answer), "a reply");
        assert_eq!(item_word(WorkNodeKind::Outcome), "an outcome");
        assert_eq!(item_word(WorkNodeKind::Comment), "a comment");
        assert_eq!(item_word(WorkNodeKind::Attachment), "an attachment");
    }

    async fn work() -> WorkGraph {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        WorkGraph::from_storage(std::sync::Arc::new(storage))
            .await
            .expect("schema")
    }

    fn node(kind: WorkNodeKind, key: &str, body: &str) -> NewWorkNode {
        NewWorkNode {
            kind,
            key: key.to_owned(),
            author: Author::new("board-test").expect("author"),
            body: body.to_owned(),
            to: Vec::new(),
        }
    }

    #[tokio::test]
    async fn an_unreadable_answer_is_a_question_error_not_a_board_failure() {
        use hylla_model::{ChangeSet, Snapshot, SnapshotWindow};
        let work = work().await;
        let settings = SettingsDb::open_in_memory().await.unwrap();
        let cols = hylla_work::board_columns(&settings)
            .await
            .unwrap()
            .declared()
            .unwrap();
        let mut good_card = free_card("good-question-neighbor");
        good_card.column = "running".into();
        let mut bad_card = free_card("bad-question-neighbor");
        bad_card.column = "running".into();
        let good = work.create_card(good_card, &cols).await.unwrap();
        let bad = work.create_card(bad_card, &cols).await.unwrap();
        let mut cascade = hylla_config::Cascade::new();
        cascade
            .push(hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).unwrap());
        let limits = hylla_work::WorkLimits::resolve(&cascade).unwrap();
        let question = work
            .ask_about_card(&bad, Author::new("orch").unwrap(), &limits, None)
            .await
            .unwrap();
        let answer = work
            .answer(&question, Author::new("orch").unwrap(), "yes")
            .await
            .unwrap();
        let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").unwrap());
        let mut row = work.storage().get_node(&scope, &answer.id).await.unwrap();
        row.core.content = Some("not valid work payload".into());
        row.version = SnapshotWindow::open(Snapshot::new(
            work.high_water().await.unwrap().value() + Snapshot::SCALE,
        ));
        work.storage()
            .apply(ChangeSet {
                scope,
                nodes: vec![row],
                edges: Vec::new(),
                evict_file_paths: Vec::new(),
            })
            .await
            .unwrap();
        let board = kanban_board(&work, &settings, None)
            .await
            .expect("other cards still load");
        assert!(
            board
                .free_cards
                .iter()
                .any(|card| card.id == good.id.as_str())
        );
        let shown = board
            .free_cards
            .iter()
            .find(|card| card.id == bad.id.as_str())
            .unwrap();
        let shown = serde_json::to_value(&shown.questions[0]).unwrap();
        assert_eq!(shown["id"], question.id.as_str());
        assert!(
            shown["error"]
                .as_str()
                .is_some_and(|error| error.contains(question.id.as_str()))
        );
        assert_eq!(shown["body"], "");
    }

    /// The person reads their own card as it was when the question was
    /// answered, text written while the card sat in their own column included
    /// (DL-574 item 3): the withholding of such words is an agent read's, never
    /// the person's. The version the answer found was written by a pin that
    /// changed no text, so the write that last changed the text decides.
    #[tokio::test]
    async fn the_person_reads_the_words_written_while_the_card_was_private() {
        let work = work().await;
        let settings = SettingsDb::open_in_memory().await.unwrap();
        let cols = hylla_work::DeclaredColumns::new(["backlog"]).unwrap();
        let card = work
            .create_card(
                hylla_work::NewCard {
                    key: "qwords-person".into(),
                    author: Author::new("orch").unwrap(),
                    title: "Original choice".into(),
                    column: "backlog".into(),
                    body: "sent words".into(),
                    to: Vec::new(),
                },
                &cols,
            )
            .await
            .unwrap();
        let limits = hylla_work::WorkLimits::resolve(&{
            let mut cascade = hylla_config::Cascade::new();
            cascade.push(
                hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).unwrap(),
            );
            cascade
        })
        .unwrap();
        let question = work
            .ask_about_card(&card, Author::new("orch").unwrap(), &limits, None)
            .await
            .unwrap();
        let board = hylla_work::Board::new(&work, &settings);
        hylla_work::board_columns(&settings).await.expect("columns");
        let private_card = board
            .place(&card, &Author::new("orch").unwrap(), "drafts", None)
            .await
            .unwrap();
        assert_eq!(private_card.column.as_deref(), Some("drafts"));
        assert_ne!(private_card.uuid, card.uuid);
        // The person edits the text only, then pins the card: the version the
        // answer finds is the pin's, so the text's own write must carry the
        // mark an agent's read keys on.
        let edited = board
            .edit(
                &private_card,
                &Author::new("orch").unwrap(),
                None,
                Some("Drafts-only words".into()),
                &limits,
            )
            .await
            .unwrap();
        let pinned = board
            .pin(&edited, &Author::new("orch").unwrap(), true)
            .await
            .unwrap();
        let answer = work
            .answer(&question, Author::new("reviewer").unwrap(), "yes")
            .await
            .unwrap();
        let answer_version = work.node_version(&answer.id).await.expect("stored answer");
        let before = Snapshot::new(answer_version.window.version_start.value() - 1);
        let history = work.history(&card.id).await.expect("stored card versions");
        let edited_version = history
            .iter()
            .find(|version| version.node.uuid == edited.uuid)
            .expect("stored text edit");
        let answer_time = history
            .iter()
            .find(|version| {
                version.window.version_start <= before
                    && version.window.version_end.is_none_or(|end| before < end)
            })
            .expect("card version at answer minus one");
        assert!(
            answer_time.window.version_start > edited_version.window.version_start,
            "the answer must read a later producer than the text edit"
        );
        assert_eq!(answer_time.node.title, edited_version.node.title);
        assert_eq!(answer_time.node.body, edited_version.node.body);
        let historical = work.card_at(&card.id, before).await.unwrap().unwrap();
        assert_eq!(historical.node.uuid, answer_time.node.uuid);
        assert_eq!(historical.column.as_deref(), Some("drafts"));
        let replaced = board
            .edit(
                &pinned,
                &Author::new("orch").unwrap(),
                Some("Sent title".into()),
                Some("Sent words".into()),
                &limits,
            )
            .await
            .unwrap();
        let replaced = board
            .set_recipients(
                &replaced,
                &Author::new("orch").unwrap(),
                vec!["reviewer".to_owned()],
            )
            .await
            .expect("addressed before sending");
        board
            .place(&replaced, &Author::new("orch").unwrap(), "backlog", None)
            .await
            .unwrap();

        let board = kanban_board(&work, &settings, None).await.expect("board");
        let shown = board
            .free_cards
            .iter()
            .find(|shown| shown.id == card.id.as_str())
            .expect("the card on the board");
        let shown = serde_json::to_value(&shown.questions[0]).unwrap();
        assert_eq!(shown["id"], question.id.as_str());
        assert_eq!(shown["title"], "Original choice");
        assert_eq!(shown["body"], "Drafts-only words");
    }

    #[tokio::test]
    async fn an_automatic_question_shows_the_edited_card_without_changing_an_explicit_question() {
        let work = work().await;
        let cols = hylla_work::DeclaredColumns::new(["todo"]).unwrap();
        let card = work.create_card(free_card("before"), &cols).await.unwrap();
        let limits = hylla_work::WorkLimits::resolve(&{
            let mut c = hylla_config::Cascade::new();
            c.push(
                hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML)
                    .expect("limits"),
            );
            c
        })
        .unwrap();
        let automatic = work
            .ask_about_card(&card, Author::new("orch").unwrap(), &limits, None)
            .await
            .unwrap();
        let explicit = work
            .ask(
                &card.id,
                hylla_work::NewQuestion {
                    key: "explicit".into(),
                    author: Author::new("orch").unwrap(),
                    title: card.title.clone().unwrap(),
                    body: card.body.clone(),
                    refs: Vec::new(),
                    to: Vec::new(),
                    terminal: None,
                },
                &limits,
                &[],
            )
            .await
            .unwrap();
        let other_card = work.create_card(free_card("other"), &cols).await.unwrap();
        let other_cause = work
            .create(
                node(
                    WorkNodeKind::Question,
                    "other-cause",
                    "Another card's question",
                ),
                &[
                    (WorkEdgeKind::On, card.id.clone()),
                    (WorkEdgeKind::CausedBy, other_card.id),
                ],
            )
            .await
            .unwrap();
        let follow_up = work
            .create(
                node(WorkNodeKind::Question, "follow-up", "A follow-up choice"),
                &[
                    (WorkEdgeKind::On, card.id.clone()),
                    (WorkEdgeKind::CausedBy, explicit.id.clone()),
                ],
            )
            .await
            .unwrap();
        let comment = work
            .create(
                node(WorkNodeKind::Comment, "cause", "Context"),
                &[(WorkEdgeKind::On, card.id.clone())],
            )
            .await
            .unwrap();
        let comment_caused = work
            .create(
                node(
                    WorkNodeKind::Question,
                    "comment-caused",
                    "A comment's choice",
                ),
                &[
                    (WorkEdgeKind::On, card.id.clone()),
                    (WorkEdgeKind::CausedBy, comment.id),
                ],
            )
            .await
            .unwrap();
        let settings = SettingsDb::open_in_memory().await.unwrap();
        let edited = hylla_work::Board::new(&work, &settings)
            .edit(
                &card,
                &Author::new("orch").unwrap(),
                Some("The current title".into()),
                Some("The current card text".into()),
                &limits,
            )
            .await
            .unwrap();
        let head = work.head().await.unwrap();
        let thread = card_thread(&head, &edited.id).await.unwrap();
        let shown = thread
            .questions
            .iter()
            .find(|q| q.id == automatic.id.as_str())
            .unwrap();
        assert_eq!(shown.title, edited.title);
        assert_eq!(shown.body, edited.body);
        let separate = thread
            .questions
            .iter()
            .find(|q| q.id == explicit.id.as_str())
            .unwrap();
        assert_eq!(separate.title, explicit.title);
        assert_eq!(separate.body, card.body);
        let differently_caused = thread
            .questions
            .iter()
            .find(|q| q.id == other_cause.id.as_str())
            .unwrap();
        assert_eq!(differently_caused.body, other_cause.body);
        for independent in [&follow_up, &comment_caused] {
            let shown = thread
                .questions
                .iter()
                .find(|q| q.id == independent.id.as_str())
                .unwrap();
            assert_eq!(shown.title, independent.title);
            assert_eq!(shown.body, independent.body);
        }
        assert_eq!(work.node(&automatic.id).await.unwrap().body, automatic.body);
        let mut old = legacy::kanban_board(&work, &settings, None).await.unwrap();
        let mut current = kanban_board(&work, &settings, None).await.unwrap();
        // Content parity stays independent of the order defect tracked by
        // board card 1952964d-6b64-4751-9e11-9675a977c07f.
        for board in [&mut old, &mut current] {
            for card in &mut board.free_cards {
                card.questions.sort_by(|a, b| a.id.cmp(&b.id));
                card.comments.sort_by(|a, b| a.id.cmp(&b.id));
            }
        }
        assert_eq!(
            old, current,
            "automatic question content agrees on both board reads"
        );
        work.create(
            node(WorkNodeKind::Answer, "answered", "yes"),
            &[(WorkEdgeKind::Answers, automatic.id.clone())],
        )
        .await
        .unwrap();
        let answered_thread = card_thread(&work.head().await.unwrap(), &edited.id)
            .await
            .unwrap();
        let answered = answered_thread
            .questions
            .iter()
            .find(|q| q.id == automatic.id.as_str())
            .unwrap();
        assert_eq!(answered.title, edited.title);
        assert_eq!(answered.body, edited.body);
        let reopened = work
            .ask_about_card(&edited, Author::new("orch").unwrap(), &limits, None)
            .await
            .unwrap();
        let blank = hylla_work::Board::new(&work, &settings)
            .edit(
                &edited,
                &Author::new("orch").unwrap(),
                None,
                Some(String::new()),
                &limits,
            )
            .await
            .unwrap();
        let thread = card_thread(&work.head().await.unwrap(), &blank.id)
            .await
            .unwrap();
        let open = thread
            .questions
            .iter()
            .find(|q| q.id == reopened.id.as_str())
            .unwrap();
        assert_eq!(open.title, blank.title);
        assert_eq!(open.body, blank.title.as_deref().unwrap());
        let prior = thread
            .questions
            .iter()
            .find(|q| q.id == automatic.id.as_str())
            .unwrap();
        assert_eq!(prior.body, edited.body);
        let old = legacy::kanban_board(&work, &settings, None).await.unwrap();
        let current = kanban_board(&work, &settings, None).await.unwrap();
        let questions = |board: &KanbanBoard| {
            let mut words: Vec<_> = board
                .free_cards
                .iter()
                .flat_map(|card| &card.questions)
                .map(|q| (q.id.clone(), q.title.clone(), q.body.clone()))
                .collect();
            words.sort();
            words
        };
        assert_eq!(
            questions(&old),
            questions(&current),
            "answered question content agrees"
        );
        work.create(
            node(WorkNodeKind::Answer, "second-answer-control", "later reply"),
            &[(WorkEdgeKind::Answers, automatic.id.clone())],
        )
        .await
        .unwrap();
        let old = legacy::kanban_board(&work, &settings, None).await.unwrap();
        let current = kanban_board(&work, &settings, None).await.unwrap();
        assert_eq!(
            questions(&old),
            questions(&current),
            "two-answer history uses the earliest row on both readers"
        );
        let shown = current
            .free_cards
            .iter()
            .flat_map(|card| &card.questions)
            .find(|q| q.id == automatic.id.as_str())
            .unwrap();
        assert_eq!(shown.body, edited.body);
    }

    /// Everyone the person may address is on the board read, each once by
    /// its current name: every bound session, then the person, then the
    /// declared defaults; an older name shows only as an alias. A session
    /// binding moves the change marker, so an open screen offers it at once.
    #[tokio::test]
    async fn the_board_offers_every_bound_session_once_and_a_bind_moves_the_mark() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_board_aliases()
            .await
            .expect("aliases");
        settings
            .board_recipients_set(&hylla_settings::BoardRecipients {
                default: vec!["hylla-main".to_owned()],
            })
            .await
            .expect("defaults");
        let work = work().await;
        settings
            .board_identity_bind("orch", "u-orch")
            .await
            .expect("bind");
        // With a session on the board and no window declared, the read
        // refuses, naming the row, rather than guess whom to list.
        let undeclared = kanban_board(&work, &settings, None)
            .await
            .expect_err("no window");
        assert!(
            undeclared.to_string().contains("board.sessions"),
            "{undeclared}"
        );
        settings
            .seed_default_board_sessions()
            .await
            .expect("window");
        let before = kanban_board_mark(&work, &settings).await.expect("mark");
        settings
            .board_identity_bind("planner", "u-planner")
            .await
            .expect("bind");
        let after = kanban_board_mark(&work, &settings).await.expect("mark");
        assert_ne!(before, after, "a new session must move the mark");

        let board = kanban_board(&work, &settings, None).await.expect("board");
        assert_eq!(board.participants, ["orch", "planner", "developer"]);
        assert_eq!(
            board.aliases.get("hylla-main").map(String::as_str),
            Some("orch")
        );
        assert_eq!(
            super::legacy::kanban_board(&work, &settings, None)
                .await
                .expect("legacy board")
                .participants,
            board.participants
        );
    }

    /// The picker offers only sessions connected within the declared window
    /// (DL-619 follow-up, card 28e9f4e5 item 1), and each one offered may be
    /// removed: it leaves the read and the mark moves. An older session is
    /// still a default when declared one, and still reachable by `@name`;
    /// removing a name nobody has is refused and changes nothing.
    #[tokio::test]
    async fn the_picker_offers_recent_sessions_and_each_can_be_removed() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_board_aliases()
            .await
            .expect("aliases");
        settings
            .seed_default_board_sessions()
            .await
            .expect("window");
        let work = work().await;
        for name in ["orch", "planner", "valv"] {
            settings
                .board_identity_bind(name, &format!("u-{name}"))
                .await
                .expect("bind");
        }
        let long_ago = "2026-01-01T00:00:00Z";
        for name in ["planner", "valv"] {
            settings
                .setting_set(
                    &format!("{}{name}", hylla_settings::BOARD_IDENTITY_KEY_PREFIX),
                    &serde_json::json!({"uuid": format!("u-{name}"), "bound_at": long_ago,
                                        "last_seen": long_ago}),
                )
                .await
                .expect("an old session");
        }
        settings
            .board_recipients_set(&hylla_settings::BoardRecipients {
                default: vec!["valv".to_owned()],
            })
            .await
            .expect("defaults");

        let board = kanban_board(&work, &settings, None).await.expect("board");
        assert_eq!(board.sessions, ["orch"], "only the recent session");
        assert_eq!(board.participants, ["orch", "developer", "valv"]);

        settings
            .board_sessions_set(&hylla_settings::BoardSessions { shown_days: 3650 })
            .await
            .expect("a wider window");
        let board = kanban_board(&work, &settings, None).await.expect("board");
        assert_eq!(
            board.sessions,
            ["orch", "planner", "valv"],
            "the user's window"
        );
        settings
            .board_sessions_set(&hylla_settings::BoardSessions { shown_days: 7 })
            .await
            .expect("back");

        // A connected session stays: taken off, its next sign of life would
        // bring it back under a new id. Refused by its older name too, and
        // nothing changes.
        let sessions = tempfile::tempdir().expect("sessions dir");
        let live = hylla_settings::claim_board_name(sessions.path(), "orch").expect("live");
        let before = kanban_board_mark(&work, &settings).await.expect("mark");
        let remove = |name: &str| {
            crate::board_control::board_session_remove(
                &settings,
                sessions.path(),
                crate::dto::BoardSessionRemoveRequest {
                    name: name.to_owned(),
                },
            )
        };
        let connected = remove("hylla-main").await.expect_err("connected");
        assert!(
            matches!(
                &connected,
                crate::work_board::CardChangeError::SessionConnected { name, holder: Some(h) }
                    if name == "orch" && h.pid == std::process::id()
            ),
            "{connected:?}"
        );
        assert!(
            connected.to_string().contains("Close that session first"),
            "{connected}"
        );
        assert_eq!(
            kanban_board_mark(&work, &settings).await.expect("mark"),
            before,
            "a refused removal changes nothing"
        );
        drop(live);
        let removed = remove("hylla-main")
            .await
            .expect("remove through an older name once it has ended");
        assert_eq!(removed.name, "orch");
        assert_ne!(
            kanban_board_mark(&work, &settings).await.expect("mark"),
            before,
            "a removal must move the mark"
        );
        let board = kanban_board(&work, &settings, None).await.expect("board");
        assert!(board.sessions.is_empty(), "{:?}", board.sessions);
        assert_eq!(board.participants, ["developer", "valv"]);
        assert_eq!(
            super::legacy::kanban_board(&work, &settings, None)
                .await
                .expect("legacy board")
                .sessions,
            board.sessions
        );

        let refused = remove("orch").await.expect_err("already gone");
        assert!(
            matches!(
                refused,
                crate::work_board::CardChangeError::NoSuchSession { .. }
            ),
            "{refused:?}"
        );
        assert_eq!(
            refused.to_string(),
            "No session called orch is on the list now. It may have been taken off already."
        );
    }

    /// A column's declared label reaches the DTO beside its id, and a column
    /// declared with none says so rather than carrying words made up here.
    #[tokio::test]
    async fn board_carries_each_columns_declared_label() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings.vocab_column_declare("triage", 1010).await.unwrap();
        settings.vocab_column_declare("intake", 1000).await.unwrap();
        assert!(
            settings
                .vocab_column_set_label("triage", Some("Sort these"))
                .await
                .unwrap()
        );
        let board = kanban_board(&work().await, &settings, None)
            .await
            .expect("board");
        let label = |name: &str| {
            board
                .columns
                .iter()
                .find(|c| c.name == name)
                .expect("declared")
                .label
                .clone()
        };
        assert_eq!(label("waiting_on_human").as_deref(), Some("Waiting on you"));
        assert_eq!(label("triage").as_deref(), Some("Sort these"));
        assert_eq!(label("intake"), None);
    }

    /// THE NAMED TEST: a declared column no compiled list ever named reaches the
    /// DTO in declared order, holding both of its cards.
    #[tokio::test]
    async fn board_lists_declared_column_in_declared_order_with_its_cards() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        // Declared out of name order, and after the shipped seed columns, so
        // position, not name or insertion, must decide.
        settings
            .vocab_column_declare("shipped", 1030)
            .await
            .unwrap();
        settings.vocab_column_declare("triage", 1010).await.unwrap();
        settings.vocab_column_declare("intake", 1000).await.unwrap();

        let work = work().await;
        let run = work
            .create(node(WorkNodeKind::Run, "run%2F1", "wf-board"), &[])
            .await
            .expect("run");
        for step in ["alpha", "beta%3Ab"] {
            work.create(
                node(WorkNodeKind::Card, &format!("run%2F1:{step}"), "triage"),
                &[(WorkEdgeKind::StepOf, run.id.clone())],
            )
            .await
            .expect("card");
        }
        let alpha = work.id_for(WorkNodeKind::Card, "run%2F1:alpha").unwrap();
        work.create(
            node(WorkNodeKind::Comment, "c1", "looks fine"),
            &[(WorkEdgeKind::On, alpha.clone())],
        )
        .await
        .unwrap();
        let q = work
            .create(
                node(WorkNodeKind::Question, "q1", "why?"),
                &[(WorkEdgeKind::On, alpha.clone())],
            )
            .await
            .unwrap();
        work.create(
            node(WorkNodeKind::Question, "q2", "and?"),
            &[(WorkEdgeKind::On, alpha.clone())],
        )
        .await
        .unwrap();
        let a1 = work
            .create(
                node(WorkNodeKind::Answer, "a1", "because"),
                &[(WorkEdgeKind::Answers, q.id.clone())],
            )
            .await
            .unwrap();
        let outcome = work
            .create(
                node(WorkNodeKind::Outcome, "o1", "drafted"),
                &[(WorkEdgeKind::On, alpha.clone())],
            )
            .await
            .unwrap();

        let board = kanban_board(&work, &settings, None).await.expect("board");

        let names: Vec<&str> = board.columns.iter().map(|c| c.name.as_str()).collect();
        assert!(
            names.ends_with(&["intake", "triage", "shipped"]),
            "declared order: {names:?}"
        );
        assert_eq!(
            board.runs,
            [KanbanRun {
                id: run.id.as_str().to_owned(),
                run_id: "run/1".into(),
                workflow: "wf-board".into(),
            }]
        );
        let in_triage: Vec<(&str, &str, usize, usize)> = board
            .cards
            .iter()
            .filter(|c| c.column == "triage")
            .map(|c| {
                (
                    c.run_id.as_str(),
                    c.step_key.as_str(),
                    c.comments.len(),
                    c.questions.len(),
                )
            })
            .collect();
        assert_eq!(
            in_triage,
            [("run/1", "alpha", 1, 2), ("run/1", "beta:b", 0, 0)]
        );

        let comment = work.id_for(WorkNodeKind::Comment, "c1").unwrap();
        let q2 = work.id_for(WorkNodeKind::Question, "q2").unwrap();
        let mut sent_at = BTreeMap::new();
        for id in [&comment, &q.id, &q2, &a1.id, &outcome.id] {
            sent_at.insert(id.clone(), work.node(id).await.expect("node").sent_at);
        }
        assert!(sent_at[&comment].is_some() && sent_at[&outcome.id].is_none());
        let sent = |id: &NodeId| sent_at[id].clone();
        let entry = |id: &NodeId, kind: &str, body: &str| KanbanEntry {
            id: id.as_str().to_owned(),
            kind: kind.into(),
            label: None,
            notify: None,
            change: None,
            author: "board-test".into(),
            body: body.into(),
            attachments: Vec::new(),
            to: Vec::new(),
            sent_at: sent(id),
            receipts: Vec::new(),
            receipts_unavailable: false,
            settings_decision: None,
            links: Vec::new(),
        };
        let question = |id: &NodeId, body: &str, answers: Vec<KanbanEntry>| KanbanQuestion {
            error: None,
            id: id.as_str().to_owned(),
            author: "board-test".into(),
            title: None,
            body: body.into(),
            label: None,
            notify: None,
            caused_by: None,
            answers,
            attachments: Vec::new(),
            to: Vec::new(),
            sent_at: sent(id),
            receipts: Vec::new(),
            receipts_unavailable: false,
            settings_request: None,
            links: Vec::new(),
        };
        let alpha_card = &board.cards[0];
        assert_eq!(alpha_card.writers, ["board-test"]);
        assert_eq!(
            alpha_card.comments,
            [entry(&comment, "comment", "looks fine")]
        );
        assert_eq!(
            alpha_card.questions,
            [
                question(&q.id, "why?", vec![entry(&a1.id, "answer", "because")]),
                question(&q2, "and?", Vec::new()),
            ],
            "every question with the answers that settle it, open ones included, as asked"
        );
        assert_eq!(
            alpha_card.outcomes,
            [entry(&outcome.id, "outcome", "drafted")]
        );
    }

    /// A card column absent from the declaration is returned, never dropped.
    #[tokio::test]
    async fn undeclared_card_column_is_returned_not_dropped() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings.vocab_column_declare("intake", 0).await.unwrap();
        let work = work().await;
        let run = work
            .create(node(WorkNodeKind::Run, "r", "wf"), &[])
            .await
            .unwrap();
        work.create(
            node(WorkNodeKind::Card, "r:s", "limbo"),
            &[(WorkEdgeKind::StepOf, run.id.clone())],
        )
        .await
        .unwrap();
        let board = kanban_board(&work, &settings, None).await.expect("board");
        assert_eq!(board.cards.len(), 1);
        assert_eq!(board.cards[0].column, "limbo");
    }

    /// A card with no run is refused by id, never shown orphaned.
    #[tokio::test]
    async fn card_without_run_is_refused_by_id() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let work = work().await;
        let card = work
            .create(node(WorkNodeKind::Card, "r:s", "intake"), &[])
            .await
            .unwrap();
        let err = kanban_board(&work, &settings, None)
            .await
            .expect_err("orphan card refused");
        assert!(
            matches!(&err, KanbanBoardError::Corrupt { id, .. } if id == card.id.as_str()),
            "{err:?}"
        );
    }

    /// A card tied to no run reads beside run cards, with its own column,
    /// title, branch and thread; it never fails the board.
    /// The desktop's board read, while cards are deleted, reads one board:
    /// a card deleted after the read began is all there or not there, never
    /// a "node not found" half way through.
    #[tokio::test]
    async fn a_board_read_racing_deletes_reads_one_consistent_board() {
        const CARDS: usize = 40;
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let work = work().await;
        let cols = hylla_work::DeclaredColumns::new(["backlog"]).unwrap();
        let mut cards = Vec::new();
        for i in 0..CARDS {
            let card = work
                .create_card(
                    hylla_work::NewCard {
                        key: format!("c{i:02}"),
                        author: Author::new("orch").unwrap(),
                        title: format!("Card {i}"),
                        column: "backlog".into(),
                        body: String::new(),
                        to: Vec::new(),
                    },
                    &cols,
                )
                .await
                .unwrap();
            work.create(
                node(WorkNodeKind::Comment, &format!("n{i:02}"), "a thread entry"),
                &[(WorkEdgeKind::On, card.id.clone())],
            )
            .await
            .unwrap();
            cards.push(card);
        }
        let done = std::sync::atomic::AtomicBool::new(false);
        let deleting = async {
            for card in &cards {
                let now = work.node(&card.id).await.unwrap();
                work.delete_card(&now).await.expect("delete");
                tokio::task::yield_now().await;
            }
            done.store(true, std::sync::atomic::Ordering::SeqCst);
        };
        let reading = async {
            let (mut reads, mut failures) = (0usize, Vec::new());
            while !done.load(std::sync::atomic::Ordering::SeqCst) {
                for read in [
                    kanban_board(&work, &settings, None).await.map(drop),
                    kanban_card(&work, cards[CARDS - 1].id.as_str())
                        .await
                        .map(drop),
                ] {
                    if let Err(e) = read {
                        failures.push(e.to_string());
                    }
                }
                reads += 1;
            }
            (reads, failures)
        };
        let ((), (reads, failures)) = tokio::join!(deleting, reading);
        assert!(reads > 0, "no read ran while cards were deleted");
        assert!(
            failures.is_empty(),
            "{} reads failed of {reads} rounds, first: {}",
            failures.len(),
            failures[0]
        );
    }

    #[tokio::test]
    async fn free_standing_card_is_listed_beside_run_cards() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let work = work().await;
        let run = work
            .create(node(WorkNodeKind::Run, "r", "wf"), &[])
            .await
            .unwrap();
        work.create(
            node(WorkNodeKind::Card, "r:s", "intake"),
            &[(WorkEdgeKind::StepOf, run.id.clone())],
        )
        .await
        .unwrap();
        let cols = hylla_work::DeclaredColumns::new(["todo", "doing"]).unwrap();
        let author = || Author::new("orch").unwrap();
        let free = work
            .create_card(
                hylla_work::NewCard {
                    key: "ka".into(),
                    author: author(),
                    title: "K-a".into(),
                    column: "todo".into(),
                    body: "free text".into(),
                    to: Vec::new(),
                },
                &cols,
            )
            .await
            .unwrap();
        let free = work
            .move_card(&free, author(), "doing", &cols)
            .await
            .unwrap();
        let free = work.link_branch(&free, author(), "work/ka").await.unwrap();
        let q = work
            .create(
                node(WorkNodeKind::Question, "q", "which?"),
                &[(WorkEdgeKind::On, free.id.clone())],
            )
            .await
            .unwrap();
        let a = work.answer(&q, author(), "this").await.unwrap();
        let created = work.history(&free.id).await.unwrap()[0]
            .window
            .version_start;
        let answered = work.node_version(&a.id).await.unwrap().window.version_start;

        let board = kanban_board(&work, &settings, None).await.expect("board");

        assert_eq!(board.cards.len(), 1);
        assert_eq!(board.cards[0].column, "intake");
        assert_eq!(
            board.free_cards,
            [KanbanFreeCard {
                id: free.id.as_str().to_owned(),
                title: "K-a".into(),
                column: "doing".into(),
                branch: Some("work/ka".into()),
                body: "free text".into(),
                attachments: Vec::new(),
                version: free.uuid.to_string(),
                author: "orch".into(),
                created_seq: created.value() / Snapshot::SCALE,
                topped_seq: created.value() / Snapshot::SCALE,
                updated_seq: answered.value() / Snapshot::SCALE,
                comments: Vec::new(),
                questions: vec![KanbanQuestion {
                    error: None,
                    id: q.id.as_str().to_owned(),
                    author: "board-test".into(),
                    title: None,
                    body: "which?".into(),
                    label: None,
                    notify: None,
                    caused_by: None,
                    answers: vec![KanbanEntry {
                        id: a.id.as_str().to_owned(),
                        kind: "answer".into(),
                        label: None,
                        notify: Some(true),
                        change: None,
                        author: "orch".into(),
                        body: "this".into(),
                        attachments: Vec::new(),
                        to: vec!["board-test".into()],
                        sent_at: a.sent_at.clone(),
                        receipts: Vec::new(),
                        receipts_unavailable: false,
                        settings_decision: None,
                        links: Vec::new(),
                    }],
                    attachments: Vec::new(),
                    to: Vec::new(),
                    sent_at: q.sent_at.clone(),
                    receipts: Vec::new(),
                    receipts_unavailable: false,
                    settings_request: None,
                    links: Vec::new(),
                }],
                outcomes: Vec::new(),
                writers: vec!["orch".into(), "board-test".into()],
                to: Vec::new(),
                sent_at: free.sent_at.clone(),
                receipts: Vec::new(),
                receipts_unavailable: false,
                pinned: false,
                kind: None,
                colour: None,
                position: Some(0),
                archived: false,
                touched_seq: answered.value() / Snapshot::SCALE,
                thread_held: true,
                links: Vec::new(),
                parent: None,
            }]
        );
    }

    /// A card carries the write that created it and the latest write to it or
    /// its thread, so the board can order cards by age and by activity. Ids are
    /// random, so id order is not age: the first card here sorts last by id.
    /// The creator stays the author after someone else moves the card.
    #[tokio::test]
    async fn cards_carry_their_creation_and_latest_change() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let work = work().await;
        let cols = hylla_work::DeclaredColumns::new(["todo", "doing"]).unwrap();
        let card = |key: &str, by: &str| hylla_work::NewCard {
            key: key.into(),
            author: Author::new(by).unwrap(),
            title: key.into(),
            column: "todo".into(),
            body: String::new(),
            to: Vec::new(),
        };
        let older = work
            .create_card(card("zz-older", "writer"), &cols)
            .await
            .unwrap();
        let newer = work
            .create_card(card("aa-newer", "orch"), &cols)
            .await
            .unwrap();
        let read = |board: &KanbanBoard, id: &NodeId| {
            board
                .free_cards
                .iter()
                .find(|c| c.id == id.as_str())
                .cloned()
                .expect("card on the board")
        };

        let board = kanban_board(&work, &settings, None).await.expect("board");
        let (o, n) = (read(&board, &older.id), read(&board, &newer.id));
        assert!(
            o.created_seq < n.created_seq,
            "created in order: {o:?} {n:?}"
        );
        assert_eq!(
            (o.updated_seq, n.updated_seq),
            (o.created_seq, n.created_seq),
            "an untouched card was last changed when it was created"
        );
        assert!(
            board.free_cards[0].id == newer.id.as_str(),
            "the read lists by id, so the newer card leads and id order is not age"
        );

        work.move_card(&older, Author::new("mover").unwrap(), "doing", &cols)
            .await
            .unwrap();
        let board = kanban_board(&work, &settings, None).await.expect("board");
        let moved = read(&board, &older.id);
        assert_eq!(moved.created_seq, o.created_seq, "a move is not a creation");
        assert!(moved.updated_seq > n.updated_seq, "a move is a change");
        assert_eq!(moved.author, "writer", "the creator, not the mover");

        work.create(
            node(WorkNodeKind::Comment, "c-newer", "seen"),
            &[(WorkEdgeKind::On, newer.id.clone())],
        )
        .await
        .unwrap();
        let q = work
            .create(
                node(WorkNodeKind::Question, "q-older", "ok?"),
                &[(WorkEdgeKind::On, older.id.clone())],
            )
            .await
            .unwrap();
        let board = kanban_board(&work, &settings, None).await.expect("board");
        let (asked, commented) = (read(&board, &older.id), read(&board, &newer.id));
        assert!(
            commented.updated_seq > moved.updated_seq,
            "a comment is a change: {commented:?}"
        );
        assert!(
            asked.updated_seq > commented.updated_seq,
            "a question is a change: {asked:?}"
        );

        work.answer(&q, Author::new("orch").unwrap(), "yes")
            .await
            .unwrap();
        let board = kanban_board(&work, &settings, None).await.expect("board");
        let answered = read(&board, &older.id);
        assert!(
            answered.updated_seq > asked.updated_seq,
            "an answer is a change"
        );
        assert_eq!(answered.created_seq, o.created_seq);
    }

    /// An escalated comment tops its card, so "newest first" puts it back on
    /// top; a plain comment does not. Its creation stays where it was, so
    /// "oldest first" still reads it as created. The node-by-node read the
    /// batched one is held equal to agrees.
    #[tokio::test]
    async fn an_escalation_tops_its_card_and_keeps_its_creation() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let work = work().await;
        let cols = hylla_work::DeclaredColumns::new(["todo"]).unwrap();
        let card = |key: &str| hylla_work::NewCard {
            key: key.into(),
            author: Author::new("orch").unwrap(),
            title: key.into(),
            column: "todo".into(),
            body: String::new(),
            to: Vec::new(),
        };
        let older = work.create_card(card("older"), &cols).await.unwrap();
        let newer = work.create_card(card("newer"), &cols).await.unwrap();
        let on = |board: &KanbanBoard, id: &NodeId| {
            board
                .free_cards
                .iter()
                .find(|c| c.id == id.as_str())
                .map(|c| (c.created_seq, c.topped_seq))
                .expect("card on the board")
        };
        let seqs = |board: &KanbanBoard| (on(board, &older.id).1, on(board, &newer.id).1);
        let first = kanban_board(&work, &settings, None).await.expect("board");
        let (o, n) = seqs(&first);
        assert!(o < n, "created in order");
        let created = on(&first, &older.id).0;
        assert_eq!(created, o, "never escalated, so topped when created");

        work.create(
            node(WorkNodeKind::Comment, "plain", "fyi"),
            &[(WorkEdgeKind::On, older.id.clone())],
        )
        .await
        .unwrap();
        let board = kanban_board(&work, &settings, None).await.expect("board");
        assert_eq!(seqs(&board), (o, n), "a plain comment does not top it");

        let escalated = work
            .escalate(
                node(WorkNodeKind::Comment, "up", "need you"),
                older.id.clone(),
            )
            .await
            .unwrap();
        assert!(escalated.escalated, "{escalated:?}");
        let board = kanban_board(&work, &settings, None).await.expect("board");
        let (o2, n2) = seqs(&board);
        assert_eq!(n2, n, "the other card keeps its place");
        assert!(o2 > n, "the escalated card is now on top: {o2} vs {n}");
        assert_eq!(
            on(&board, &older.id).0,
            created,
            "an escalation is not a creation"
        );
        assert_eq!(
            super::legacy::kanban_board(&work, &settings, None)
                .await
                .expect("legacy board"),
            board,
            "both reads agree"
        );
    }

    /// A card's own attachments and its comment's ride the board read with
    /// their name, size, hash and type, and never the desktop path;
    /// `attachment_read` serves the bytes by id.
    #[tokio::test]
    async fn attachments_ride_the_board_and_read_back_by_id() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let work = work().await;
        let cols = hylla_work::DeclaredColumns::new(["todo"]).unwrap();
        let author = || Author::new("orch").unwrap();
        let card = work
            .create_card(
                hylla_work::NewCard {
                    key: "k".into(),
                    author: author(),
                    title: "K".into(),
                    column: "todo".into(),
                    body: String::new(),
                    to: Vec::new(),
                },
                &cols,
            )
            .await
            .unwrap();
        let comment = work
            .create(
                node(WorkNodeKind::Comment, "c", "see"),
                &[(WorkEdgeKind::On, card.id.clone())],
            )
            .await
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("shot.png");
        std::fs::write(&png, b"\x89PNG\r\n\x1a\nbody").unwrap();
        let policy = hylla_work::AttachPolicy::new(
            hylla_settings::shipped_attachment_limits()
                .unwrap()
                .max_bytes,
        );
        let file = hylla_work::AttachmentFile::probe(&png, None, &policy).unwrap();
        let on_card = work.attach(&card.id, author(), file.clone()).await.unwrap();
        work.attach(&comment.id, author(), file).await.unwrap();

        let board = kanban_board(&work, &settings, None).await.expect("board");
        let free = &board.free_cards[0];
        assert_eq!(free.attachments.len(), 1);
        let a = &free.attachments[0];
        assert_eq!(a.attachment_id, on_card.id.as_str());
        assert_eq!(a.file_name, "shot.png");
        assert_eq!(a.media_type, "image/png");
        assert_eq!(a.size, 12);
        assert_eq!(free.comments[0].attachments.len(), 1);
        // Where each file was saved is shown with it (DL-532 item 3), as its
        // folder, under that one key and no other.
        let folder = std::fs::canonicalize(dir.path()).expect("canonical");
        let folder = folder.to_str().expect("utf-8 temp dir");
        assert_eq!(a.folder, folder);
        let wire = serde_json::to_string(&board).expect("board serializes");
        let keyed = format!("\"folder\":{}", serde_json::to_string(folder).unwrap());
        assert_eq!(wire.matches(folder).count(), 2, "{wire}");
        assert_eq!(wire.matches(&keyed).count(), 2, "{wire}");
        assert!(wire.contains("\"file_name\":\"shot.png\""), "{wire}");
        let at = a.added_at.as_deref().expect("when it was added");
        assert!(at.ends_with('Z'), "{at}");

        // No declared limit: refused before the file is touched.
        assert!(matches!(
            attachment_read(&work, &settings, &a.attachment_id).await,
            Err(KanbanBoardError::AttachmentLimitsUndeclared)
        ));
        settings.seed_default_attachment_limits().await.unwrap();
        attachment_trust_set(&work, &settings, &a.attachment_id, TrustDecision::Trusted)
            .await
            .unwrap();

        let (meta, bytes) = attachment_read(&work, &settings, &a.attachment_id)
            .await
            .unwrap();
        assert_eq!(meta, *a);
        assert_eq!(bytes, b"\x89PNG\r\n\x1a\nbody");
        assert!(matches!(
            attachment_read(&work, &settings, card.id.as_str()).await,
            Err(KanbanBoardError::Work(WorkError::UnknownAttachment { .. }))
        ));

        // A limit lowered below the file's size binds the read.
        settings
            .attachment_limits_set(&hylla_settings::AttachmentLimits {
                max_bytes: std::num::NonZeroU64::new(4).unwrap(),
            })
            .await
            .unwrap();
        assert!(matches!(
            attachment_read(&work, &settings, &a.attachment_id).await,
            Err(KanbanBoardError::Work(WorkError::AttachmentTooLarge { .. }))
        ));
    }

    /// No reader gets a linked file's bytes until the owner trusts that file.
    /// The refusal carries what the prompt shows; a denial is kept in the
    /// settings file; new content at the same path is asked about again; and
    /// an attach straight to the work graph, as an agent's is, grants nothing.
    #[tokio::test]
    async fn a_linked_file_is_read_only_once_the_owner_trusts_it() {
        let data = tempfile::tempdir().unwrap();
        let settings_path =
            camino::Utf8PathBuf::from_path_buf(data.path().join("settings.db")).unwrap();
        let settings = SettingsDb::open(&settings_path).await.expect("settings");
        settings.seed_default_attachment_limits().await.unwrap();
        let work = WorkGraph::from_storage(std::sync::Arc::new(
            SqliteStorage::open_local(data.path().join("work.db"))
                .await
                .expect("work.db"),
        ))
        .await
        .expect("schema");
        let cols = hylla_work::DeclaredColumns::new(["todo"]).unwrap();
        let card = work
            .create_card(
                hylla_work::NewCard {
                    key: "k".into(),
                    author: Author::new("orch").unwrap(),
                    title: "Read the paper".into(),
                    column: "todo".into(),
                    body: String::new(),
                    to: Vec::new(),
                },
                &cols,
            )
            .await
            .unwrap();
        let comment = work
            .create(
                node(WorkNodeKind::Comment, "c", "see"),
                &[(WorkEdgeKind::On, card.id.clone())],
            )
            .await
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let pdf = dir.path().join("paper.pdf");
        std::fs::write(&pdf, b"%PDF-1.7\nfirst").unwrap();
        let policy = hylla_work::AttachPolicy::new(
            hylla_settings::shipped_attachment_limits()
                .unwrap()
                .max_bytes,
        );
        let probe = || hylla_work::AttachmentFile::probe(&pdf, None, &policy).unwrap();
        let attached = work
            .attach(&card.id, Author::new("research-agent").unwrap(), probe())
            .await
            .unwrap();
        let id = attached.id.as_str();

        // Attached by an agent, never answered: refused, with the facts.
        let untrusted = |got: Result<(KanbanAttachment, Vec<u8>), KanbanBoardError>| match got {
            Err(KanbanBoardError::AttachmentUntrusted(trust)) => *trust,
            Err(other) => panic!("refused for another reason: {other}"),
            Ok((_, bytes)) => panic!("{} bytes of an untrusted file were read", bytes.len()),
        };
        let asked = untrusted(attachment_read(&work, &settings, id).await);
        let recorded = probe();
        assert_eq!(
            asked,
            AttachmentTrust {
                attachment_id: id.to_owned(),
                state: "unknown".into(),
                file_name: "paper.pdf".into(),
                path: recorded.path().to_owned(),
                size: 14,
                media_type: "application/pdf".into(),
                sha256: recorded.sha256().to_owned(),
                attached_by: "research-agent".into(),
                attached_to: "card".into(),
                card_title: Some("Read the paper".into()),
                commit: None,
                folder: std::path::Path::new(recorded.path())
                    .parent()
                    .and_then(std::path::Path::to_str)
                    .map(str::to_owned),
                trusted_folder: None,
            }
        );
        let refusal = attachment_refusal(&KanbanBoardError::AttachmentUntrusted(Box::new(
            asked.clone(),
        )));
        assert_eq!(
            refusal.error,
            "The file paper.pdf is outside every folder you trust. Hylla asks first."
        );
        assert_eq!(refusal.trust, Some(Box::new(asked)));
        assert!(settings.file_trust_list().await.unwrap().is_empty());

        // "Don't open" is kept, in the settings file, across a restart.
        let denied = attachment_trust_set(&work, &settings, id, TrustDecision::Denied)
            .await
            .unwrap();
        assert_eq!(denied.state, "denied");
        drop(settings);
        let settings = SettingsDb::open(&settings_path).await.expect("reopen");
        let still = untrusted(attachment_read(&work, &settings, id).await);
        assert_eq!(still.state, "denied");
        assert_eq!(
            untrusted_words(&still),
            "You chose not to open the file paper.pdf."
        );

        // The owner's yes trusts the file's folder: it opens, and keeps
        // opening, and the "Don't open" kept for it is gone.
        let trusted = attachment_trust_set(&work, &settings, id, TrustDecision::Trusted)
            .await
            .unwrap();
        assert_eq!(trusted.state, "trusted");
        assert_eq!(trusted.trusted_folder, trusted.folder);
        assert!(settings.file_trust_list().await.unwrap().is_empty());
        for _ in 0..2 {
            let (_, bytes) = attachment_read(&work, &settings, id).await.unwrap();
            assert_eq!(bytes, b"%PDF-1.7\nfirst");
        }
        // DL-428 item 1: another file an agent links from that folder opens
        // with no question of its own.
        let sibling = dir.path().join("figure.png");
        std::fs::write(&sibling, b"\x89PNG\r\n\x1a\nfig").unwrap();
        let other = work
            .attach(
                &card.id,
                Author::new("research-agent").unwrap(),
                hylla_work::AttachmentFile::probe(&sibling, None, &policy).unwrap(),
            )
            .await
            .unwrap();
        let (_, bytes) = attachment_read(&work, &settings, other.id.as_str())
            .await
            .expect("a file in a trusted folder opens without asking");
        assert_eq!(bytes, b"\x89PNG\r\n\x1a\nfig");
        // One file, one row: another link to the same file is trusted too,
        // and says which card it belongs to through its comment.
        let again = work
            .attach(&comment.id, Author::new("orch").unwrap(), probe())
            .await
            .unwrap();
        assert!(
            attachment_read(&work, &settings, again.id.as_str())
                .await
                .is_ok()
        );

        // The trusted file is still bound by every other check.
        settings
            .attachment_limits_set(&hylla_settings::AttachmentLimits {
                max_bytes: std::num::NonZeroU64::new(4).unwrap(),
            })
            .await
            .unwrap();
        assert!(matches!(
            attachment_read(&work, &settings, id).await,
            Err(KanbanBoardError::Work(WorkError::AttachmentTooLarge { .. }))
        ));
        settings
            .attachment_limits_set(&hylla_settings::shipped_attachment_limits().unwrap())
            .await
            .unwrap();

        // New content at the same path: the old link says the file changed on
        // disk, and a link to the new content opens, being in a trusted
        // folder (DL-677 item 3: no per-file prompt there).
        std::fs::write(&pdf, b"%PDF-1.7\nsecond").unwrap();
        assert!(matches!(
            attachment_read(&work, &settings, id).await,
            Err(KanbanBoardError::Work(WorkError::AttachmentChanged { .. }))
        ));
        let newer = work
            .attach(&comment.id, Author::new("orch").unwrap(), probe())
            .await
            .unwrap();
        let (_, bytes) = attachment_read(&work, &settings, newer.id.as_str())
            .await
            .expect("new content in a trusted folder opens");
        assert_eq!(bytes, b"%PDF-1.7\nsecond");

        // Undo in Settings > Trusted folders: back to asking, now with what
        // the prompt says about a comment's file.
        let folder = trusted.folder.clone().expect("a folder to trust");
        assert!(settings.trust_revoke(&folder).await.unwrap());
        let asked_again = untrusted(attachment_read(&work, &settings, newer.id.as_str()).await);
        assert_eq!(
            (
                asked_again.state.as_str(),
                asked_again.attached_to.as_str(),
                asked_again.card_title.as_deref(),
                asked_again.trusted_folder.as_deref(),
            ),
            ("unknown", "comment", Some("Read the paper"), None)
        );
        // A "Don't open" answered about the old content no longer matches the
        // new: the prompt says the file changed.
        settings
            .file_trust_set(recorded.path(), recorded.sha256(), TrustDecision::Denied)
            .await
            .unwrap();
        let changed = untrusted(attachment_read(&work, &settings, newer.id.as_str()).await);
        assert_eq!(changed.state, "changed");
        assert_eq!(
            untrusted_words(&changed),
            "The file paper.pdf changed since you decided. Hylla asks again."
        );

        // Only the two answers a person can give are answers.
        assert_eq!(owner_decision("trusted"), Ok(TrustDecision::Trusted));
        assert_eq!(owner_decision("denied"), Ok(TrustDecision::Denied));
        assert!(owner_decision("unknown").is_err());
        assert!(owner_decision("").is_err());
        assert!(matches!(
            attachment_trust_set(&work, &settings, card.id.as_str(), TrustDecision::Trusted).await,
            Err(KanbanBoardError::Work(WorkError::UnknownAttachment { .. }))
        ));
    }

    /// Every attachment refusal the desktop shows starts with a capital,
    /// names the file by its name alone, and keeps the full path and reason
    /// for "More".
    #[test]
    fn a_refusal_names_the_file_and_keeps_the_path_for_more() {
        let path = "/Users/someone/private/shots/quadrants.png";
        let cases = [
            (
                WorkError::AttachmentGone {
                    path: path.into(),
                    reason: "No such file".into(),
                },
                "The file quadrants.png was moved or deleted after it was attached.",
            ),
            (
                WorkError::AttachmentChanged { path: path.into() },
                "The file quadrants.png changed after it was attached. Attach it again to share the new version.",
            ),
            (
                WorkError::AttachmentTooLarge {
                    path: path.into(),
                    size: 2048,
                    max_bytes: 1024,
                },
                "The file quadrants.png is 2.0 KB, over the 1.0 KB limit. To open it, raise \"Largest attachment\" in Settings.",
            ),
            (
                WorkError::AttachmentRefused {
                    path: path.into(),
                    reason: "files under /Users/someone/private are never read".into(),
                },
                "Hylla will not read the file quadrants.png. Select More to see why.",
            ),
            (
                WorkError::UnknownAttachment {
                    id: "hylla.work@main/attachment/nope".into(),
                },
                "This file is no longer on the board.",
            ),
        ];
        for (e, words) in cases {
            let refusal = attachment_refusal(&KanbanBoardError::Work(e));
            assert_eq!(refusal.error, words);
            assert!(!refusal.error.contains('/'), "{}", refusal.error);
            let detail = refusal.detail.expect("the full text waits behind More");
            assert!(detail.starts_with(char::is_uppercase), "{detail}");
            if !words.starts_with("This file") {
                assert!(detail.contains(path), "{detail}");
            }
        }
        let gone = attachment_refusal(&KanbanBoardError::Work(WorkError::AttachmentGone {
            path: path.into(),
            reason: "No such file".into(),
        }));
        assert_eq!(
            gone.detail.as_deref(),
            Some("File: /Users/someone/private/shots/quadrants.png\nWhy: No such file")
        );
        let limits = attachment_refusal(&KanbanBoardError::AttachmentLimitsUndeclared);
        assert!(
            limits.error.starts_with("No attachment size limit"),
            "{limits:?}"
        );
        assert_eq!(limits.detail, None);
        let wire = serde_json::to_value(AttachmentRefusal::with_detail("A.", "b")).expect("json");
        assert_eq!(wire, serde_json::json!({"error": "A.", "detail": "b"}));
        assert_eq!(the_file("/"), "this file");
        assert_eq!(sentence("the file x"), "The file x");
    }

    /// An archived card leaves the desktop board; unarchived, it returns.
    #[tokio::test]
    async fn an_archived_card_is_off_the_board_until_unarchived() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let work = work().await;
        let cols = hylla_work::DeclaredColumns::new(["todo"]).unwrap();
        let author = || Author::new("orch").unwrap();
        let card = work
            .create_card(
                hylla_work::NewCard {
                    key: "old".into(),
                    author: author(),
                    title: "Old".into(),
                    column: "todo".into(),
                    body: "done with".into(),
                    to: Vec::new(),
                },
                &cols,
            )
            .await
            .unwrap();
        let archived = work.archive_card(&card, author()).await.unwrap();
        let board = kanban_board(&work, &settings, None).await.expect("board");
        assert!(board.free_cards.is_empty(), "{:?}", board.free_cards);

        work.unarchive_card(&archived, author()).await.unwrap();
        let board = kanban_board(&work, &settings, None).await.expect("board");
        assert_eq!(board.free_cards.len(), 1);
    }

    /// A follow-up names the question it replies to; a `caused_by` edge to
    /// anything but a question makes no follow-up.
    #[tokio::test]
    async fn follow_up_question_names_the_question_it_follows() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let work = work().await;
        let cols = hylla_work::DeclaredColumns::new(["todo"]).unwrap();
        let card = work
            .create_card(
                hylla_work::NewCard {
                    key: "k".into(),
                    author: Author::new("orch").unwrap(),
                    title: "K".into(),
                    column: "todo".into(),
                    body: String::new(),
                    to: Vec::new(),
                },
                &cols,
            )
            .await
            .unwrap();
        let on = (WorkEdgeKind::On, card.id.clone());
        let first = work
            .create(
                node(WorkNodeKind::Question, "q1", "which?"),
                std::slice::from_ref(&on),
            )
            .await
            .unwrap();
        let note = work
            .create(
                node(WorkNodeKind::Comment, "c", "fyi"),
                std::slice::from_ref(&on),
            )
            .await
            .unwrap();
        let follow = work
            .create(
                node(WorkNodeKind::Question, "q2", "and then?"),
                &[on.clone(), (WorkEdgeKind::CausedBy, first.id.clone())],
            )
            .await
            .unwrap();
        let prompted = work
            .create(
                node(WorkNodeKind::Question, "q3", "prompted by a comment"),
                &[on, (WorkEdgeKind::CausedBy, note.id.clone())],
            )
            .await
            .unwrap();

        let board = kanban_board(&work, &settings, None).await.expect("board");

        let links: Vec<(&str, Option<&str>)> = board.free_cards[0]
            .questions
            .iter()
            .map(|q| (q.id.as_str(), q.caused_by.as_deref()))
            .collect();
        assert_eq!(
            links,
            [
                (first.id.as_str(), None),
                (follow.id.as_str(), Some(first.id.as_str())),
                (prompted.id.as_str(), None),
            ]
        );
    }

    fn free_card(key: &str) -> hylla_work::NewCard {
        hylla_work::NewCard {
            key: key.into(),
            author: Author::new("orch").unwrap(),
            title: key.into(),
            column: "todo".into(),
            body: "b".into(),
            to: Vec::new(),
        }
    }

    /// A deleted card and its thread leave the board; the other card stays.
    #[tokio::test]
    async fn a_deleted_card_leaves_the_board_with_its_thread() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let work = work().await;
        let cols = hylla_work::DeclaredColumns::new(["todo"]).unwrap();
        let gone = work.create_card(free_card("gone"), &cols).await.unwrap();
        work.create_card(free_card("stays"), &cols).await.unwrap();
        let asked = work
            .create(
                node(WorkNodeKind::Question, "q", "why?"),
                &[(WorkEdgeKind::On, gone.id.clone())],
            )
            .await
            .unwrap();

        let outcome = kanban_card_delete(
            &work,
            gone.id.as_str(),
            &gone.uuid.to_string(),
            &[asked.id.to_string()],
        )
        .await
        .expect("delete");
        assert_eq!(
            outcome,
            CardDeleteOutcome {
                card_id: gone.id.as_str().to_owned(),
                nodes_closed: 2,
                assignments_left: Vec::new(),
                queue_push_failed: None,
            }
        );
        let board = kanban_board(&work, &settings, None).await.expect("board");
        let titles: Vec<&str> = board.free_cards.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(titles, ["stays"]);
    }

    /// A card deleted while the board is being read is never half seen: the
    /// view taken before the delete still holds it with its whole thread, and
    /// the next view does not hold it at all.
    #[tokio::test]
    async fn a_card_deleted_mid_read_is_wholly_in_or_wholly_out() {
        let work = work().await;
        let cols = hylla_work::DeclaredColumns::new(["todo"]).unwrap();
        let gone = work.create_card(free_card("gone"), &cols).await.unwrap();
        work.create_card(free_card("stays"), &cols).await.unwrap();
        work.create(
            node(WorkNodeKind::Question, "q", "why?"),
            &[(WorkEdgeKind::On, gone.id.clone())],
        )
        .await
        .unwrap();
        let before = BoardView::read(&work).await.unwrap();

        work.delete_card(&gone).await.expect("delete");

        let titles = async |view: &BoardView| {
            let mut out = Vec::new();
            for id in view.head.ids_of(WorkNodeKind::Card) {
                match view.entry(&id).await.expect("the view reads whole") {
                    Some(BoardEntry::Free(card)) => {
                        out.push((card.title, card.questions.len()));
                    }
                    Some(BoardEntry::Run(card)) => panic!("no run card was made: {card:?}"),
                    Some(BoardEntry::Archived(card)) => panic!("no card was archived: {card:?}"),
                    None => {}
                }
            }
            out.sort();
            out
        };
        assert_eq!(
            titles(&before).await,
            [("gone".to_owned(), 1), ("stays".to_owned(), 0)],
            "the view pinned before the delete keeps the card and its question"
        );
        let after = BoardView::read(&work).await.unwrap();
        assert_eq!(titles(&after).await, [("stays".to_owned(), 0)]);
    }

    /// A thread row gone under a card that is still open is not a delete, so the
    /// board read fails naming it rather than dropping the card.
    #[tokio::test]
    async fn a_thread_row_missing_under_an_open_card_fails_the_read() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let work = work().await;
        let cols = hylla_work::DeclaredColumns::new(["todo"]).unwrap();
        let card = work.create_card(free_card("held"), &cols).await.unwrap();
        let remark = work
            .create(
                node(WorkNodeKind::Comment, "c", "a remark"),
                &[(WorkEdgeKind::On, card.id.clone())],
            )
            .await
            .unwrap();
        // Close the comment's row alone, leaving its edge open: a state no
        // Hylla write produces.
        let scope = Scope::Artifact(ArtifactRef::new(WORK_ARTIFACT_ID, WORK_BRANCH).unwrap());
        let head = work
            .storage()
            .graph_head(Some(scope.clone()))
            .await
            .unwrap();
        let at =
            hylla_model::Snapshot::committed(head.max_snapshot / hylla_model::Snapshot::SCALE + 1)
                .unwrap();
        let row = work.storage().get_node(&scope, &remark.id).await.unwrap();
        work.storage()
            .apply(hylla_model::ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![Node {
                    version: row.version.close(at).unwrap(),
                    ..row
                }],
                edges: Vec::new(),
            })
            .await
            .unwrap();

        let err = kanban_board(&work, &settings, None)
            .await
            .expect_err("a dangling thread edge under an open card must fail the read");
        assert!(
            matches!(
                &err,
                KanbanBoardError::Work(WorkError::Storage(StorageError::NodeNotFound { id, .. }))
                    if *id == remark.id
            ),
            "{err:?}"
        );
    }

    /// The person's screens call the work graph directly, so a malformed row
    /// still names itself in the error they get.
    #[tokio::test]
    async fn a_malformed_card_row_keeps_its_id_for_the_person() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let work = work().await;
        let cols = hylla_work::DeclaredColumns::new(["todo"]).unwrap();
        let card = work.create_card(free_card("held"), &cols).await.unwrap();
        let scope = Scope::Artifact(ArtifactRef::new(WORK_ARTIFACT_ID, WORK_BRANCH).unwrap());
        let mut row = work.storage().get_node(&scope, &card.id).await.unwrap();
        row.core.content = Some("{".into());
        let mark = work.storage().high_water(&scope).await.unwrap();
        row.version = hylla_model::SnapshotWindow::open(
            hylla_model::Snapshot::committed(mark.value() / hylla_model::Snapshot::SCALE + 1)
                .unwrap(),
        );
        work.storage()
            .apply(hylla_model::ChangeSet {
                scope,
                evict_file_paths: Vec::new(),
                nodes: vec![row],
                edges: Vec::new(),
            })
            .await
            .unwrap();

        let err = kanban_board(&work, &settings, None)
            .await
            .expect_err("a malformed card row must fail the read");
        assert!(err.to_string().contains(card.id.as_str()), "{err}");
    }

    /// Each refusal is typed, names what it refused, and closes nothing.
    #[tokio::test]
    async fn a_delete_is_refused_by_name_and_closes_nothing() {
        let work = work().await;
        let cols = hylla_work::DeclaredColumns::new(["todo"]).unwrap();
        let limits = hylla_work::WorkLimits::resolve(&{
            let mut c = hylla_config::Cascade::new();
            c.push(
                hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML)
                    .expect("limits"),
            );
            c
        })
        .unwrap();
        let parent = work.create_card(free_card("parent"), &cols).await.unwrap();
        let child = work
            .create_card_referencing(
                free_card("child"),
                &cols,
                &limits,
                Vec::new(),
                &[],
                Some(&parent.id),
            )
            .await
            .unwrap();
        let run_card = work
            .create(node(WorkNodeKind::Card, "r:s", "intake"), &[])
            .await
            .unwrap();

        let unknown = kanban_card_delete(&work, "hylla.work@main/card/nobody", "", &[])
            .await
            .expect_err("unknown");
        assert!(
            matches!(&unknown, CardDeleteError::UnknownCard { card_id } if card_id == "hylla.work@main/card/nobody"),
            "{unknown:?}"
        );
        let step = kanban_card_delete(&work, run_card.id.as_str(), &run_card.uuid.to_string(), &[])
            .await
            .expect_err("a run's card");
        assert!(
            matches!(&step, CardDeleteError::NotABoardCard { .. }),
            "{step:?}"
        );
        let held = kanban_card_delete(&work, parent.id.as_str(), &parent.uuid.to_string(), &[])
            .await
            .expect_err("a parent");
        assert!(
            matches!(&held, CardDeleteError::StillReferenced { by, .. } if by == &[child.id.as_str().to_owned()]),
            "{held:?}"
        );
        assert_eq!(
            held.to_string(),
            "Still linked from the card “child”. Delete those first.",
            "the refusal names who points at it as a person reads it"
        );
        for id in [&parent.id, &child.id, &run_card.id] {
            assert!(work.node(id).await.is_ok(), "{id} still open");
        }
    }

    /// A thread that differs from the one the person was shown — a comment
    /// added since, or one they saw that is gone — refuses the delete.
    #[tokio::test]
    async fn a_thread_changed_since_it_was_shown_refuses_the_delete() {
        let work = work().await;
        let cols = hylla_work::DeclaredColumns::new(["todo"]).unwrap();
        let card = work.create_card(free_card("shown"), &cols).await.unwrap();
        let seen = work
            .create(
                node(WorkNodeKind::Comment, "seen", "shown to the person"),
                &[(WorkEdgeKind::On, card.id.clone())],
            )
            .await
            .unwrap();
        let unseen = work
            .create(
                node(
                    WorkNodeKind::Comment,
                    "unseen",
                    "added after the panel opened",
                ),
                &[(WorkEdgeKind::On, card.id.clone())],
            )
            .await
            .unwrap();

        for (shown, changed) in [
            (
                vec![seen.id.to_string()],
                " (someone added to or removed from its thread)",
            ),
            (Vec::new(), " (someone added to or removed from its thread)"),
            (
                vec![
                    seen.id.to_string(),
                    unseen.id.to_string(),
                    "not an id".into(),
                ],
                " (someone added to or removed from its thread)",
            ),
            (
                vec![
                    seen.id.to_string(),
                    seen.id.to_string(),
                    unseen.id.to_string(),
                ],
                "",
            ),
        ] {
            let err = kanban_card_delete(&work, card.id.as_str(), &card.uuid.to_string(), &shown)
                .await
                .expect_err("the thread differs from what was shown");
            assert!(
                matches!(&err, CardDeleteError::Drift { .. }),
                "{shown:?}: {err:?}"
            );
            // Said to the person in plain words: no id, no "writer", and the
            // change when another writer's is the one known.
            assert_eq!(
                err.to_string(),
                format!(
                    "This card changed while it was being deleted{changed}, so it is still \
                     here. Nothing was lost. Delete it again."
                ),
                "{shown:?}"
            );
            assert!(
                work.node(&unseen.id).await.is_ok(),
                "{shown:?}: nothing closed"
            );
        }
        kanban_card_delete(
            &work,
            card.id.as_str(),
            &card.uuid.to_string(),
            &[unseen.id.to_string(), seen.id.to_string()],
        )
        .await
        .expect("the thread as shown");
    }

    /// A card changed since the person was shown it — retitled, moved,
    /// archived — refuses the delete, and nothing closes.
    #[tokio::test]
    async fn a_card_changed_since_it_was_shown_refuses_the_delete() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let work = work().await;
        let cols = hylla_work::DeclaredColumns::new(["todo", "done"]).unwrap();
        work.create_card(free_card("shown"), &cols).await.unwrap();
        let shown = kanban_board(&work, &settings, None)
            .await
            .expect("board")
            .free_cards
            .pop()
            .expect("the card as the person was shown it");
        let id = crate::parse_node_id(&shown.id).unwrap();
        let card = work.node(&id).await.unwrap();
        let moved = work
            .move_card(&card, Author::new("agent").unwrap(), "done", &cols)
            .await
            .unwrap();

        for (version, changed) in [
            (shown.version.as_str(), " (someone moved it to done)"),
            ("not a version", ""),
        ] {
            let err = kanban_card_delete(&work, &shown.id, version, &[])
                .await
                .expect_err("the card differs from what was shown");
            assert!(
                matches!(&err, CardDeleteError::Drift { .. }),
                "{version}: {err:?}"
            );
            // The person reads what changed, never an id or a "writer".
            assert_eq!(
                err.to_string(),
                format!(
                    "This card changed while it was being deleted{changed}, so it is still \
                     here. Nothing was lost. Delete it again."
                ),
                "{version}"
            );
            assert!(work.node(&id).await.is_ok(), "{version}: nothing closed");
        }
        kanban_card_delete(&work, &shown.id, &moved.uuid.to_string(), &[])
            .await
            .expect("the card as it stands now");
    }

    /// The board card as the board shows it, and the settings declaring
    /// `todo` and `done` beside the shipped columns.
    async fn shown_free_card(work: &WorkGraph) -> (SettingsDb, KanbanFreeCard) {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings.vocab_column_declare("todo", 1000).await.unwrap();
        settings.vocab_column_declare("done", 1010).await.unwrap();
        let cols = hylla_work::DeclaredColumns::new(["todo", "done"]).unwrap();
        work.create_card(free_card("shown"), &cols).await.unwrap();
        let shown = kanban_board(work, &settings, None)
            .await
            .expect("board")
            .free_cards
            .pop()
            .expect("the card as the person was shown it");
        (settings, shown)
    }

    /// A person's move lands the card in the declared column they chose, under
    /// their name, and the board reads it there.
    #[tokio::test]
    async fn a_move_lands_the_card_in_the_column_chosen() {
        let work = work().await;
        let (settings, shown) = shown_free_card(&work).await;
        let person = || Author::new("evan").unwrap();

        let moved = kanban_card_move(
            &work,
            &settings,
            &shown.id,
            &shown.version,
            "done",
            None,
            person(),
        )
        .await
        .expect("move");
        assert_eq!(moved.actor, "evan");
        assert!(moved.changed);
        let moved = moved.card;
        assert_eq!(
            (
                moved.card_id.as_str(),
                moved.column.as_str(),
                moved.archived
            ),
            (shown.id.as_str(), "done", false)
        );
        assert_ne!(moved.version, shown.version, "a move is a new version");
        let board = kanban_board(&work, &settings, None).await.expect("board");
        assert_eq!(
            board
                .free_cards
                .iter()
                .map(|c| (c.column.as_str(), c.version.as_str()))
                .collect::<Vec<_>>(),
            [("done", moved.version.as_str())]
        );
        let node = work
            .node(&crate::parse_node_id(&shown.id).unwrap())
            .await
            .unwrap();
        assert_eq!(node.author.as_str(), "evan");
    }

    /// A move or an archive is refused, writing nothing, for a card changed
    /// since it was shown, a column the board does not declare, an id that
    /// names no card, and a run's own card.
    #[tokio::test]
    async fn a_move_or_archive_refuses_what_the_person_was_not_shown() {
        let work = work().await;
        let (settings, shown) = shown_free_card(&work).await;
        let id = crate::parse_node_id(&shown.id).unwrap();
        let person = || Author::new("evan").unwrap();
        let cols = hylla_work::DeclaredColumns::new(["todo", "done"]).unwrap();
        let card = work.node(&id).await.unwrap();
        let moved = work
            .move_card(&card, Author::new("agent").unwrap(), "done", &cols)
            .await
            .unwrap();
        let step = work
            .create(node(WorkNodeKind::Card, "r:s", "intake"), &[])
            .await
            .unwrap();
        let step_version = step.uuid.to_string();

        let refusals = [
            (
                "stale move",
                kanban_card_move(
                    &work,
                    &settings,
                    &shown.id,
                    &shown.version,
                    "todo",
                    None,
                    person(),
                )
                .await
                .map(|outcome| outcome.card),
            ),
            (
                "stale archive",
                kanban_card_archive(&work, &settings, &shown.id, &shown.version, true, person())
                    .await,
            ),
            (
                "undeclared column",
                kanban_card_move(
                    &work,
                    &settings,
                    &shown.id,
                    &moved.uuid.to_string(),
                    "nowhere",
                    None,
                    person(),
                )
                .await
                .map(|outcome| outcome.card),
            ),
            (
                "unknown card",
                kanban_card_archive(
                    &work,
                    &settings,
                    "hylla.work@main/card/none",
                    "v",
                    true,
                    person(),
                )
                .await,
            ),
            (
                "run card",
                kanban_card_archive(
                    &work,
                    &settings,
                    step.id.as_str(),
                    &step_version,
                    true,
                    person(),
                )
                .await,
            ),
        ];
        let kinds: Vec<(&str, &str)> = refusals
            .iter()
            .map(|(what, got)| {
                (
                    *what,
                    match got {
                        Err(CardChangeError::Drift { .. }) => "drift",
                        Err(CardChangeError::UndeclaredColumn { .. }) => "undeclared",
                        Err(CardChangeError::UnknownCard { .. }) => "unknown",
                        Err(CardChangeError::NotABoardCard { .. }) => "run card",
                        Err(other) => panic!("{what}: refused for another reason: {other}"),
                        Ok(done) => panic!("{what}: not refused: {done:?}"),
                    },
                )
            })
            .collect();
        assert_eq!(
            kinds,
            [
                ("stale move", "drift"),
                ("stale archive", "drift"),
                ("undeclared column", "undeclared"),
                ("unknown card", "unknown"),
                ("run card", "run card"),
            ]
        );
        let now = work.node(&id).await.unwrap();
        assert_eq!(
            (now.uuid, now.column.as_deref(), now.archived),
            (moved.uuid, Some("done"), false),
            "no refusal wrote anything"
        );
    }

    /// The person's own routes keep what the other writer did, word for word,
    /// whether the card went to an open column or to one that is theirs alone.
    /// A stale version fires the refusal every time, with no race to time. Only an
    /// agent's edge says the one fixed sentence.
    #[tokio::test]
    async fn a_stale_move_or_archive_tells_the_person_what_changed_in_full() {
        for private in [false, true] {
            let work = work().await;
            let (settings, shown) = shown_free_card(&work).await;
            let person = || Author::new("evan").unwrap();
            settings
                .board_column_set_private("done", private)
                .await
                .unwrap();
            let id = crate::parse_node_id(&shown.id).unwrap();
            let card = work.node(&id).await.unwrap();
            let cols = hylla_work::DeclaredColumns::new(["todo", "done"]).unwrap();
            work.move_card(&card, Author::new("agent").unwrap(), "done", &cols)
                .await
                .unwrap();
            let words = format!(
                "another writer moved it to done first, so card {:?} was not changed; reload and \
                 try again",
                shown.id
            );

            let stale_move = kanban_card_move(
                &work,
                &settings,
                &shown.id,
                &shown.version,
                "todo",
                None,
                person(),
            )
            .await
            .map(|outcome| outcome.card)
            .expect_err("the card differs from what was shown");
            assert_eq!(stale_move.to_string(), words, "private: {private}");

            let stale_archive =
                kanban_card_archive(&work, &settings, &shown.id, &shown.version, true, person())
                    .await
                    .expect_err("the card differs from what was shown");
            assert_eq!(stale_archive.to_string(), words, "private: {private}");
        }
    }

    /// A version the card never had stays one refusal for the person, in today's words: the
    /// agent's split of it from a drift reaches no screen.
    #[tokio::test]
    async fn a_version_the_card_never_had_keeps_the_persons_words() {
        let work = work().await;
        let (settings, shown) = shown_free_card(&work).await;
        let refused = kanban_card_move(
            &work,
            &settings,
            &shown.id,
            "not a version",
            "done",
            None,
            Author::new("evan").unwrap(),
        )
        .await
        .map(|outcome| outcome.card)
        .expect_err("never a version of this card");
        assert_eq!(
            refused.to_string(),
            format!(
                "\"not a version\" is no version this node ever had, so card {:?} was not \
                 changed; reload and try again",
                shown.id
            )
        );
        assert!(
            matches!(&refused, CardChangeError::Drift { .. }),
            "{refused:?}"
        );
    }

    /// An archived card leaves the board and keeps its thread: nothing on it
    /// is deleted.
    #[tokio::test]
    async fn an_archive_takes_the_card_off_the_board_and_keeps_its_thread() {
        let work = work().await;
        let (settings, shown) = shown_free_card(&work).await;
        let id = crate::parse_node_id(&shown.id).unwrap();
        let comment = work
            .create(
                node(WorkNodeKind::Comment, "c", "kept"),
                &[(WorkEdgeKind::On, id.clone())],
            )
            .await
            .unwrap();
        let shown = kanban_board(&work, &settings, None)
            .await
            .expect("board")
            .free_cards
            .pop()
            .expect("the card with its comment");

        let archived = kanban_card_archive(
            &work,
            &settings,
            &shown.id,
            &shown.version,
            true,
            Author::new("evan").unwrap(),
        )
        .await
        .expect("archive");
        assert_eq!(
            (archived.column.as_str(), archived.archived),
            ("todo", true)
        );
        let board = kanban_board(&work, &settings, None).await.expect("board");
        assert!(board.free_cards.is_empty(), "{:?}", board.free_cards);
        assert_eq!(work.node(&comment.id).await.unwrap().body, "kept");
        assert!(work.node(&id).await.unwrap().archived);
        // It waits in the Archived lane, hidden until the person shows it, and
        // Restore brings it back to its column. Hidden, the lane is counted
        // and ships no card.
        assert!(!board.archived_lane_shown);
        assert_eq!(board.archived_count, 1);
        assert!(
            board.archived_cards.is_empty(),
            "{:?}",
            board.archived_cards
        );
        settings.board_archived_lane_set(true).await.unwrap();
        let board = kanban_board(&work, &settings, None).await.expect("board");
        assert_eq!(board.archived_count, 1);
        let lane: Vec<(&str, bool, Option<usize>)> = board
            .archived_cards
            .iter()
            .map(|c| (c.id.as_str(), c.archived, c.position))
            .collect();
        assert_eq!(lane, [(shown.id.as_str(), true, None)]);
        let restored = kanban_card_archive(
            &work,
            &settings,
            &shown.id,
            &archived.version,
            false,
            Author::new("evan").unwrap(),
        )
        .await
        .expect("restore");
        assert!(!restored.archived);
        let board = kanban_board(&work, &settings, None).await.expect("board");
        assert!(board.archived_cards.is_empty());
        assert_eq!(board.archived_count, 0);
        let back = board.free_cards.first().expect("back on the board");
        assert_eq!(back.position, Some(0));
        let lines: Vec<&str> = back
            .comments
            .iter()
            .filter(|c| c.kind == "board_change")
            .map(|c| c.body.as_str())
            .collect();
        assert_eq!(lines, ["Archived.", "Restored to todo."]);
    }

    /// A board whose archived cards carry long threads stays small while the
    /// Archived lane is hidden, counting what it hides, and carries every one
    /// of them once the lane is shown. Read over a work.db on disk.
    #[tokio::test]
    async fn a_hidden_archived_lane_keeps_the_board_small_and_counts_it() {
        const ARCHIVED: usize = 300;
        const LIVE: usize = 40;
        // About the bulk of one long thread: 3 comments of 5 KB.
        let comment = "word ".repeat(1000);
        let dir = tempfile::tempdir().expect("dir");
        let storage = SqliteStorage::open_local(dir.path().join("work.db"))
            .await
            .expect("work.db");
        let work = WorkGraph::from_storage(std::sync::Arc::new(storage))
            .await
            .expect("schema");
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings.vocab_column_declare("todo", 1000).await.unwrap();
        let cols = hylla_work::DeclaredColumns::new(["todo"]).unwrap();
        let mut archived_ids = Vec::new();
        for n in 0..ARCHIVED + LIVE {
            let card = work
                .create_card(free_card(&format!("card-{n}")), &cols)
                .await
                .unwrap();
            for c in 0..3 {
                work.create(
                    node(WorkNodeKind::Comment, &format!("c-{n}-{c}"), &comment),
                    &[(WorkEdgeKind::On, card.id.clone())],
                )
                .await
                .unwrap();
            }
            if n < ARCHIVED {
                let now = work.node(&card.id).await.unwrap();
                kanban_card_archive(
                    &work,
                    &settings,
                    card.id.as_str(),
                    &now.uuid.to_string(),
                    true,
                    Author::new("evan").unwrap(),
                )
                .await
                .expect("archive");
                archived_ids.push(card.id.as_str().to_owned());
            }
        }
        let size = |board: &KanbanBoard| serde_json::to_vec(board).expect("json").len();

        let hidden = kanban_board(&work, &settings, None).await.expect("board");
        assert!(!hidden.archived_lane_shown);
        assert_eq!(hidden.archived_count, ARCHIVED);
        assert!(hidden.archived_cards.is_empty());
        assert_eq!(hidden.free_cards.len(), LIVE);
        let hidden_bytes = size(&hidden);

        settings.board_archived_lane_set(true).await.unwrap();
        let shown = kanban_board(&work, &settings, None).await.expect("board");
        assert_eq!(shown.archived_count, ARCHIVED);
        let mut listed: Vec<String> = shown.archived_cards.iter().map(|c| c.id.clone()).collect();
        listed.sort();
        archived_ids.sort();
        assert_eq!(listed, archived_ids, "every archived card, none dropped");
        assert!(
            shown.archived_cards.iter().all(|c| c.comments.len() >= 3),
            "each archived card keeps its thread"
        );
        assert_eq!(shown.free_cards, hidden.free_cards);
        let shown_bytes = size(&shown);
        // Measured here, read with --no-capture.
        eprintln!(
            "board json: lane hidden {hidden_bytes} bytes, lane shown {shown_bytes} bytes \
             ({ARCHIVED} archived, {LIVE} live, 3 x {} byte comments each)",
            comment.len()
        );
        // The phone link's frame limit is 4 MiB; the hidden board answers
        // with only the live cards.
        assert!(
            shown_bytes > 4 * 1024 * 1024,
            "fixture reaches the limit: {shown_bytes}"
        );
        assert!(
            hidden_bytes < shown_bytes / 4,
            "hidden {hidden_bytes} vs shown {shown_bytes}"
        );
    }

    /// The facts about a linked file, path and trust included, for the file
    /// as it is now: what opening it where every file opens needs. A file
    /// changed since the answer is asked about again, and the answer is then
    /// about the new bytes.
    #[tokio::test]
    async fn a_linked_files_trust_is_about_the_file_as_it_is_now() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings.seed_default_attachment_limits().await.unwrap();
        let work = work().await;
        let cols = hylla_work::DeclaredColumns::new(["todo"]).unwrap();
        let card = work.create_card(free_card("k"), &cols).await.unwrap();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("notes.md");
        std::fs::write(&file, b"# notes").unwrap();
        let policy = hylla_work::AttachPolicy::new(
            hylla_settings::shipped_attachment_limits()
                .unwrap()
                .max_bytes,
        );
        let probe = hylla_work::AttachmentFile::probe(&file, None, &policy).unwrap();
        let path = probe.path().to_owned();
        let attached = work
            .attach(&card.id, Author::new("orch").unwrap(), probe)
            .await
            .unwrap();
        let id = attached.id.as_str();

        let asked = attachment_trust(&work, &settings, id).await.expect("facts");
        assert_eq!(
            (
                asked.state.as_str(),
                asked.path.as_str(),
                asked.file_name.as_str()
            ),
            ("unknown", path.as_str(), "notes.md")
        );
        attachment_trust_set(&work, &settings, id, TrustDecision::Trusted)
            .await
            .unwrap();
        let trusted = attachment_trust(&work, &settings, id).await.expect("facts");
        assert_eq!(trusted.state, "trusted");

        // Edited since: the yes was about its folder, so the new bytes open
        // too, and the facts are about them.
        std::fs::write(&file, b"# notes, edited").unwrap();
        let edited = attachment_trust(&work, &settings, id).await.expect("facts");
        assert_eq!((edited.state.as_str(), edited.size), ("trusted", 15));
        // A "Don't open" is about these bytes; edited again, the folder's
        // trust decides once more.
        let denied = attachment_trust_set(&work, &settings, id, TrustDecision::Denied)
            .await
            .unwrap();
        assert_eq!(denied.state, "denied");
        std::fs::write(&file, b"# notes, edited twice").unwrap();
        assert_eq!(
            attachment_trust(&work, &settings, id).await.unwrap().state,
            "trusted"
        );

        // Gone from disk: nothing to decide about, said as a refusal.
        std::fs::remove_file(&file).unwrap();
        assert!(matches!(
            attachment_trust(&work, &settings, id).await,
            Err(KanbanBoardError::Work(WorkError::AttachmentPath { .. }))
        ));
        assert!(matches!(
            attachment_trust(&work, &settings, "not an id").await,
            Err(KanbanBoardError::Work(WorkError::UnknownAttachment { .. }))
        ));
    }

    /// A refusal names a thread node with the card it hangs on and marks an
    /// archived card, so a person can find what holds theirs.
    #[tokio::test]
    async fn a_refusal_names_where_a_referrer_hangs_and_whether_it_is_hidden() {
        let work = work().await;
        let cols = hylla_work::DeclaredColumns::new(["todo"]).unwrap();
        let target = work.create_card(free_card("target"), &cols).await.unwrap();
        let elsewhere = work
            .create_card(free_card("elsewhere"), &cols)
            .await
            .unwrap();
        let pointer = work
            .create(
                node(WorkNodeKind::Comment, "pointer", "see target"),
                &[
                    (WorkEdgeKind::On, elsewhere.id.clone()),
                    (WorkEdgeKind::RefersTo, target.id.clone()),
                ],
            )
            .await
            .unwrap();
        assert_eq!(
            referrer_name(&work, &pointer.id).await.unwrap().as_deref(),
            Some("a comment on the card “elsewhere”")
        );
        let hidden = work
            .archive_card(&elsewhere, Author::new("orch").unwrap())
            .await
            .unwrap();
        assert_eq!(
            referrer_name(&work, &hidden.id).await.unwrap().as_deref(),
            Some("the archived card “elsewhere”")
        );
        assert_eq!(
            referrer_name(&work, &pointer.id).await.unwrap().as_deref(),
            Some("a comment on the archived card “elsewhere”")
        );

        // A referrer gone between the refusal and its naming is no referrer.
        let gone = work.create_card(free_card("gone"), &cols).await.unwrap();
        work.delete_card(&gone).await.unwrap();
        assert_eq!(referrer_name(&work, &gone.id).await.unwrap(), None);
    }

    /// Opening a link checks where its file lives, on its comment's card, and
    /// reads no row of any other card, so it costs the same on a board of any
    /// size. The file is untrusted, so the open answers the trust question.
    #[tokio::test]
    async fn opening_a_link_reads_no_row_of_another_card() {
        use hylla_config::{
            Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML,
        };
        let data = tempfile::tempdir().expect("owned work database");
        let path =
            camino::Utf8PathBuf::from_path_buf(data.path().join("work.db")).expect("utf8 path");
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("write policy"));
        cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits"));
        let work = WorkGraph::open_at(&path, &cascade)
            .await
            .expect("file work graph");
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_attachment_limits()
            .await
            .expect("limits");
        let cols = hylla_work::DeclaredColumns::new(["todo"]).expect("columns");
        let card = work
            .create_card(free_card("linked"), &cols)
            .await
            .expect("card");
        let comment = work
            .create(
                node(WorkNodeKind::Comment, "c", "see"),
                &[(WorkEdgeKind::On, card.id.clone())],
            )
            .await
            .expect("comment");
        let dir = tempfile::tempdir().expect("file folder");
        let pdf = dir.path().join("paper.pdf");
        std::fs::write(&pdf, b"%PDF-1.7\nfirst").expect("file");
        let policy = hylla_work::AttachPolicy::new(
            hylla_settings::shipped_attachment_limits()
                .expect("shipped limits")
                .max_bytes,
        );
        let attached = work
            .attach(
                &comment.id,
                Author::new("research-agent").expect("author"),
                hylla_work::AttachmentFile::probe(&pdf, None, &policy).expect("probe"),
            )
            .await
            .expect("attached");
        let id = attached.id.as_str().to_owned();
        // (other cards, rows the open read)
        let mut measured: Vec<(usize, u64)> = Vec::new();
        let mut created = 0;
        for unrelated in [0, 16, 64] {
            for index in created..unrelated {
                let other = work
                    .create_card(free_card(&format!("other-{index}")), &cols)
                    .await
                    .expect("other card");
                for entry in 0..2 {
                    work.create(
                        node(
                            WorkNodeKind::Comment,
                            &format!("other-thread-{index}-{entry}"),
                            &"Another card's thread. ".repeat(32),
                        ),
                        &[(WorkEdgeKind::On, other.id.clone())],
                    )
                    .await
                    .expect("other thread entry");
                }
            }
            created = unrelated;
            let before = work
                .reader_payload_row_count()
                .expect("real adapter observer");
            let read = link_read(&work, &settings, &id).await.expect("opened");
            measured.push((
                unrelated,
                work.reader_payload_row_count().expect("rows") - before,
            ));
            assert!(
                matches!(read, LinkRead::TrustRequired { .. }),
                "an untrusted file asks first: {read:?}"
            );
        }
        let (_, alone) = measured[0];
        for &(unrelated, rows) in &measured {
            assert_eq!(
                rows, alone,
                "beside {unrelated} other cards opening a link read {rows} rows; \
                 beside none it read {alone}: {measured:?}"
            );
        }
    }

    #[test]
    fn unescape_inverts_the_projection_escape_and_refuses_unknown() {
        let id = crate::parse_node_id("hylla.work@main/card/x").expect("id");
        assert_eq!(unescape(&id, "a%252Fb%2Fc%3Ad").unwrap(), "a%2Fb/c:d");
        assert!(unescape(&id, "a%zz").is_err());
        assert!(unescape(&id, "a%2").is_err());
    }
}
