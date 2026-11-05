//! Content-only thread differences; authorization belongs to the pinned reader.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use super::{CardDto, QuestionDto, WorkEntryDto};

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Cursor {
    #[serde(rename = "c")]
    pub card: String,
    #[serde(rename = "r")]
    pub caller: String,
    #[serde(rename = "s")]
    pub at: i64,
    #[serde(rename = "v")]
    pub context: String,
    #[serde(rename = "d")]
    pub decisions: String,
}

pub(super) fn digest(bytes: &[u8]) -> String {
    hex(&ring::digest::digest(&ring::digest::SHA256, bytes).as_ref()[..16])
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Result<Vec<u8>, ()> {
    if text.len() % 2 != 0 {
        return Err(());
    }
    text.as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            let digit = |value: u8| match value {
                b'0'..=b'9' => Ok(value - b'0'),
                b'a'..=b'f' => Ok(value - b'a' + 10),
                _ => Err(()),
            };
            Ok(digit(pair[0])? * 16 + digit(pair[1])?)
        })
        .collect()
}

pub(super) fn seal(cursor: &Cursor, key: &ring::hmac::Key) -> Result<String, serde_json::Error> {
    let payload = serde_json::to_vec(cursor)?;
    let tag = ring::hmac::sign(key, &payload);
    Ok(format!("thread-v1:{}:{}", hex(&payload), hex(tag.as_ref())))
}

pub(super) fn validate(
    cursor: &Cursor,
    card: &str,
    caller: &str,
    context: &str,
    high_water: i64,
) -> Result<(), ()> {
    if cursor.card != card
        || cursor.caller != caller
        || cursor.context != context
        || cursor.at < 0
        || cursor.at > high_water
        || cursor.at % hylla_model::Snapshot::SCALE != 0
    {
        return Err(());
    }
    Ok(())
}

pub(super) fn open(token: &str, key: &ring::hmac::Key) -> Result<Cursor, ()> {
    let mut parts = token.split(':');
    if parts.next() != Some("thread-v1") {
        return Err(());
    }
    let payload = unhex(parts.next().ok_or(())?)?;
    let tag = unhex(parts.next().ok_or(())?)?;
    if parts.next().is_some() {
        return Err(());
    }
    ring::hmac::verify(key, &payload, &tag).map_err(|_| ())?;
    serde_json::from_slice(&payload).map_err(|_| ())
}

fn entry(value: &WorkEntryDto) -> Value {
    let WorkEntryDto {
        node_id,
        kind,
        label,
        notify,
        change,
        author,
        body,
        escalated,
        to,
        sent_at,
        attachments,
        links,
    } = value;
    json!({
        "node_id": node_id, "kind": kind, "label": label,
        "notify": notify, "change": change, "author": author,
        "body": body, "escalated": escalated, "to": to,
        "sent_at": sent_at, "attachments": attachments, "links": links,
    })
}

fn question(value: &QuestionDto) -> Value {
    let QuestionDto {
        node_id,
        author,
        title,
        body,
        label,
        notify,
        open,
        answers,
        caused_by,
        follow_ups,
        refs,
        work_refs,
        to,
        sent_at,
        attachments,
        links,
    } = value;
    json!({
        "node_id": node_id, "author": author, "title": title,
        "body": body, "label": label, "notify": notify,
        "open": open, "answers": answers.iter().map(entry).collect::<Vec<_>>(),
        "caused_by": caused_by, "follow_ups": follow_ups,
        "refs": refs, "work_refs": work_refs, "to": to,
        "sent_at": sent_at, "attachments": attachments, "links": links,
    })
}

fn content(card: &CardDto) -> BTreeMap<String, Value> {
    card.comments
        .iter()
        .chain(&card.outcomes)
        .map(|value| (value.node_id.clone(), entry(value)))
        .chain(
            card.questions
                .iter()
                .map(|value| (value.node_id.clone(), question(value))),
        )
        .collect()
}

fn ids(card: &CardDto) -> BTreeSet<String> {
    card.comments
        .iter()
        .chain(&card.outcomes)
        .map(|value| value.node_id.clone())
        .chain(card.questions.iter().flat_map(|question| {
            std::iter::once(question.node_id.clone())
                .chain(question.answers.iter().map(|answer| answer.node_id.clone()))
        }))
        .collect()
}

/// Both inputs must already be sight-filtered. Counts and the header remain whole.
/// Attachment fields come from pinned stored metadata, including copy-of names and
/// pins; no file trust or current filesystem probe is part of AttachmentDto.
/// Link keys/target IDs are stored, but person names and target visibility resolve
/// from reader context. Both sides require the same bound names/visibility view.
/// A changed question replaces its complete prior question, including its answers.
/// A previously visible link becoming redacted can reveal that its target went
/// private, but the changed entry must carry no private title or key.
pub(super) fn retain_changes(
    previous: &CardDto,
    current: &mut CardDto,
    decisions_changed: bool,
) -> Vec<String> {
    let before = content(previous);
    let after = content(current);
    let removed = ids(previous).difference(&ids(current)).cloned().collect();
    let changed = |id: &str| before.get(id) != after.get(id);
    current.comments.retain(|value| changed(&value.node_id));
    current.outcomes.retain(|value| changed(&value.node_id));
    current
        .questions
        .retain(|value| decisions_changed || changed(&value.node_id));
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(body: &str) -> WorkEntryDto {
        WorkEntryDto {
            node_id: "comment-a".into(),
            kind: "comment".into(),
            label: None,
            notify: None,
            change: None,
            author: "writer".into(),
            body: body.into(),
            escalated: false,
            to: Vec::new(),
            sent_at: None,
            attachments: Vec::new(),
            links: Vec::new(),
        }
    }

    fn card() -> CardDto {
        CardDto {
            card_id: "card".into(),
            node_id: "card-node".into(),
            author: "writer".into(),
            body: "body".into(),
            title: Some("title".into()),
            column: Some("backlog".into()),
            branch: None,
            parent_card_id: None,
            archived: false,
            pinned: false,
            kind: None,
            colour: None,
            position: Some(0),
            version: "version".into(),
            created_seq: 1,
            topped_seq: 1,
            updated_seq: 1,
            counts: super::super::ThreadCounts {
                comments: 1,
                questions: 0,
                open_questions: 0,
                outcomes: 0,
            },
            refs: Vec::new(),
            work_refs: Vec::new(),
            to: Vec::new(),
            editors: Vec::new(),
            sent_at: None,
            attachments: Vec::new(),
            links: Vec::new(),
            comments: vec![note("same")],
            questions: Vec::new(),
            outcomes: Vec::new(),
            threads_omitted: false,
        }
    }

    fn asked() -> QuestionDto {
        QuestionDto {
            node_id: "question-a".into(),
            author: "writer".into(),
            title: Some("Which?".into()),
            body: "question".into(),
            label: None,
            notify: None,
            open: true,
            answers: Vec::new(),
            caused_by: Vec::new(),
            follow_ups: Vec::new(),
            refs: Vec::new(),
            work_refs: Vec::new(),
            to: Vec::new(),
            sent_at: None,
            attachments: Vec::new(),
            links: Vec::new(),
        }
    }

    #[test]
    fn unchanged_thread_is_empty_without_filtering_header_or_counts() {
        let before = card();
        let mut after = card();
        after.updated_seq = 7;
        assert!(retain_changes(&before, &mut after, false).is_empty());
        assert!(after.comments.is_empty());
        assert_eq!(after.updated_seq, 7);
        assert_eq!(after.counts.comments, 1);
        assert_eq!(after.title.as_deref(), Some("title"));
    }

    #[test]
    fn edits_and_deleted_answers_replace_the_whole_question_and_report_removed_ids() {
        let mut before = card();
        let mut question = asked();
        let mut answer = note("answer");
        answer.node_id = "answer-a".into();
        answer.kind = "answer".into();
        question.answers.push(answer);
        question.open = false;
        before.questions.push(question);
        let mut after = card();
        after.comments[0].body = "edited".into();
        after.questions.push(asked());
        assert_eq!(retain_changes(&before, &mut after, false), vec!["answer-a"]);
        assert_eq!(after.comments.len(), 1);
        assert_eq!(after.questions.len(), 1);
        assert!(after.questions[0].open);
        assert!(after.questions[0].answers.is_empty());
    }

    #[test]
    fn new_and_removed_comments_do_not_resend_an_unchanged_question() {
        let mut before = card();
        before.questions.push(asked());
        let mut after = card();
        after.comments[0].node_id = "comment-new".into();
        after.questions.push(asked());
        assert_eq!(
            retain_changes(&before, &mut after, false),
            vec!["comment-a"]
        );
        assert_eq!(after.comments.len(), 1);
        assert_eq!(after.comments[0].node_id, "comment-new");
        assert!(after.questions.is_empty());
    }

    #[test]
    fn a_redacted_link_resends_the_entry_without_the_private_target_identity() {
        let mut before = card();
        before.comments[0].links.push(super::super::LinkDto {
            key: "related".into(),
            target: super::super::LinkTargetDto::Card {
                card_id: "private-target-key".into(),
                node_id: "private-target-id".into(),
            },
        });
        let mut after = card();
        after.comments[0].links.push(super::super::LinkDto {
            key: "related".into(),
            target: super::super::LinkTargetDto::Unseen,
        });
        assert!(retain_changes(&before, &mut after, false).is_empty());
        assert_eq!(after.comments.len(), 1);
        let sent = serde_json::to_string(&after.comments).expect("delta");
        assert!(!sent.contains("private-target-key"), "{sent}");
        assert!(!sent.contains("private-target-id"), "{sent}");
        assert!(sent.contains("unseen"), "{sent}");
    }

    #[test]
    fn decision_context_change_refreshes_questions_even_at_the_same_work_pin() {
        let mut before = card();
        before.questions.push(asked());
        let mut after = card();
        after.questions.push(asked());
        assert!(retain_changes(&before, &mut after, true).is_empty());
        assert!(after.comments.is_empty());
        assert_eq!(after.questions.len(), 1);
    }

    #[test]
    fn authenticated_cursor_still_requires_real_caller_context_and_valid_pin() {
        let mut cursor = Cursor {
            card: "card".into(),
            caller: "serve-a".into(),
            at: hylla_model::Snapshot::SCALE,
            context: "declarations".into(),
            decisions: "decisions".into(),
        };
        assert!(validate(&cursor, "card", "serve-a", "declarations", cursor.at).is_ok());
        assert!(validate(&cursor, "card", "serve-b", "declarations", cursor.at).is_err());
        assert!(validate(&cursor, "other", "serve-a", "declarations", cursor.at).is_err());
        assert!(validate(&cursor, "card", "serve-a", "changed", cursor.at).is_err());
        assert!(validate(&cursor, "card", "serve-a", "declarations", 0).is_err());
        cursor.at = -hylla_model::Snapshot::SCALE;
        assert!(
            validate(
                &cursor,
                "card",
                "serve-a",
                "declarations",
                hylla_model::Snapshot::SCALE
            )
            .is_err()
        );
        cursor.at = 1;
        assert!(
            validate(
                &cursor,
                "card",
                "serve-a",
                "declarations",
                hylla_model::Snapshot::SCALE
            )
            .is_err()
        );
    }

    #[test]
    fn cursor_seal_rejects_forged_payload_tags_and_foreign_serves() {
        let key =
            ring::hmac::Key::generate(ring::hmac::HMAC_SHA256, &ring::rand::SystemRandom::new())
                .expect("random key");
        let cursor = Cursor {
            card: "card".into(),
            caller: "reader".into(),
            at: 1_000_000,
            context: "context".into(),
            decisions: "decisions".into(),
        };
        let token = seal(&cursor, &key).expect("token");
        assert_eq!(open(&token, &key).expect("honest cursor").card, "card");
        let parts: Vec<_> = token.split(':').collect();
        for payload in [
            Cursor {
                card: "other".into(),
                ..cursor.clone()
            },
            Cursor {
                card: cursor.card.clone(),
                caller: "other".into(),
                at: cursor.at,
                context: cursor.context.clone(),
                decisions: cursor.decisions.clone(),
            },
            Cursor {
                card: cursor.card.clone(),
                caller: cursor.caller.clone(),
                at: 0,
                context: cursor.context.clone(),
                decisions: cursor.decisions.clone(),
            },
            Cursor {
                card: cursor.card.clone(),
                caller: cursor.caller.clone(),
                at: cursor.at,
                context: "forged".into(),
                decisions: cursor.decisions.clone(),
            },
        ] {
            let forged = format!(
                "thread-v1:{}:{}",
                hex(&serde_json::to_vec(&payload).expect("payload")),
                parts[2]
            );
            assert!(open(&forged, &key).is_err());
        }
        assert!(open(&token[..token.len() - 2], &key).is_err());
        let foreign =
            ring::hmac::Key::generate(ring::hmac::HMAC_SHA256, &ring::rand::SystemRandom::new())
                .expect("foreign key");
        assert!(open(&token, &foreign).is_err());
    }

    #[test]
    fn entry_projection_distinguishes_edits_and_keeps_stored_time() {
        let old = note("before");
        assert_eq!(entry(&old), entry(&note("before")));
        assert_ne!(entry(&old), entry(&note("after")));
        let mut stamped = note("before");
        stamped.sent_at = Some("2026-11-04T00:00:00Z".into());
        assert_ne!(entry(&old), entry(&stamped));
    }
}
