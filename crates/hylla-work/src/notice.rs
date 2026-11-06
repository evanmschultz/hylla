//! Current bell state, independent of the board graph and its clock.

use crate::{WorkError, WorkGraph, WorkNodeKind, now_rfc3339};
use hylla_model::NodeId;
use hylla_storage::{WorkNoticeMetadata, WorkNoticeMutation};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeSource {
    Terminal,
    Local,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeKind {
    Attention,
    Finished,
    Error,
    Command,
    Question,
    Comment,
}

impl NoticeKind {
    #[must_use]
    pub fn is_board(self) -> bool {
        matches!(self, Self::Question | Self::Comment)
    }
}

/// Bell payload. Reading the bell does not acknowledge the board item it names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoticeRecord {
    pub source: NoticeSource,
    pub agent: String,
    pub kind: NoticeKind,
    pub tab_id: u32,
    pub leaf_id: u32,
    pub session: Option<u32>,
    pub shell_pid: Option<u32>,
    pub title: Option<String>,
    pub question_id: Option<String>,
    pub origin: Option<String>,
    pub at: String,
    pub read: bool,
}

impl NoticeRecord {
    pub(crate) fn check(&self) -> Result<(), WorkError> {
        let bad = |reason: String| Err(WorkError::BadNotice { reason });
        if self.agent.trim().is_empty() {
            return bad("it names no agent or kind of thing".to_owned());
        }
        for (field, value) in [
            ("title", &self.title),
            ("question", &self.question_id),
            ("origin", &self.origin),
        ] {
            if value.as_deref().is_some_and(|v| v.trim().is_empty()) {
                return bad(format!("its {field} is blank"));
            }
        }
        match (self.kind.is_board(), &self.question_id) {
            (true, None) => {
                return bad(format!(
                    "a {:?} notice names no board question to open",
                    self.kind
                ));
            }
            (false, Some(_)) => {
                return bad(format!("a {:?} notice opens no board question", self.kind));
            }
            _ => {}
        }
        if time::OffsetDateTime::parse(&self.at, &time::format_description::well_known::Rfc3339)
            .is_err()
        {
            return bad(format!("its time {:?} is not RFC 3339", self.at));
        }
        Ok(())
    }
}

/// Caller-owned identity lets a page display a notice before the write returns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewNotice {
    pub key: Uuid,
    pub source: NoticeSource,
    pub agent: String,
    pub kind: NoticeKind,
    pub tab_id: u32,
    pub leaf_id: u32,
    pub session: Option<u32>,
    pub shell_pid: Option<u32>,
    pub title: Option<String>,
    pub question_id: Option<String>,
    pub origin: Option<String>,
    pub read: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub id: NodeId,
    pub key: Uuid,
    pub uuid: Uuid,
    pub record: NoticeRecord,
}

impl WorkGraph {
    fn notice_id(&self, key: Uuid) -> Result<NodeId, WorkError> {
        self.id_for(WorkNodeKind::Notice, &key.to_string())
    }

    /// Adds current bell state without a graph write.
    /// # Errors
    /// Invalid payload, duplicate identity, serialization or storage failure.
    pub async fn notice_add(&self, new: NewNotice) -> Result<Notice, WorkError> {
        let record = NoticeRecord {
            source: new.source,
            agent: new.agent,
            kind: new.kind,
            tab_id: new.tab_id,
            leaf_id: new.leaf_id,
            session: new.session,
            shell_pid: new.shell_pid,
            title: new.title,
            question_id: new.question_id,
            origin: new.origin,
            at: now_rfc3339().map_err(|reason| WorkError::Clock { reason })?,
            read: new.read,
        };
        record.check()?;
        let notice = Notice {
            id: self.notice_id(new.key)?,
            key: new.key,
            uuid: Uuid::new_v4(),
            record,
        };
        let row = WorkNoticeMetadata {
            id: notice.id.clone(),
            key: notice.key.to_string(),
            uuid: notice.uuid.to_string(),
            record: serde_json::to_value(&notice.record).map_err(|e| WorkError::BadNotice {
                reason: e.to_string(),
            })?,
        };
        if self
            .storage
            .mutate_work_notice_metadata(&self.scope, WorkNoticeMutation::Add(row))
            .await?
            == 0
        {
            return Err(WorkError::AlreadyExists { id: notice.id });
        }
        Ok(notice)
    }

    /// Current bell entries, newest first; no historical metadata is inferred.
    /// # Errors
    /// Invalid payload or storage failure.
    pub async fn notices(&self) -> Result<Vec<Notice>, WorkError> {
        let rows = self.storage.work_notices_metadata(&self.scope).await?;
        let mut notices = Vec::new();
        for row in rows {
            let record: NoticeRecord =
                serde_json::from_value(row.record).map_err(|e| WorkError::BadNotice {
                    reason: e.to_string(),
                })?;
            record.check()?;
            let uuid = Uuid::parse_str(&row.uuid).map_err(|e| WorkError::BadNotice {
                reason: e.to_string(),
            })?;
            let key = Uuid::parse_str(&row.key).map_err(|e| WorkError::BadNotice {
                reason: e.to_string(),
            })?;
            notices.push(Notice {
                id: row.id,
                uuid,
                key,
                record,
            });
        }
        notices.sort_by(|a, b| b.record.at.cmp(&a.record.at).then(b.key.cmp(&a.key)));
        Ok(notices)
    }

    /// Marks current bell entries read. Does not acknowledge their board targets.
    /// # Errors
    /// Storage failure.
    pub async fn notices_read(&self, keys: &[Uuid]) -> Result<usize, WorkError> {
        Ok(self
            .storage
            .mutate_work_notice_metadata(
                &self.scope,
                WorkNoticeMutation::Read(keys.iter().map(ToString::to_string).collect()),
            )
            .await?)
    }

    /// Removes current bell entries. Already removed keys are harmless.
    /// # Errors
    /// Storage failure.
    pub async fn notices_clear(&self, keys: &[Uuid]) -> Result<usize, WorkError> {
        Ok(self
            .storage
            .mutate_work_notice_metadata(
                &self.scope,
                WorkNoticeMutation::Clear(keys.iter().map(ToString::to_string).collect()),
            )
            .await?)
    }
}
