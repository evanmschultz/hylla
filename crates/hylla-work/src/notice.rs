//! The person's bell: one node per notice, kept until they clear it or open
//! what it points to. Nothing here caps how many are kept.
//!
//! Clearing a notice closes its device actions with it, so no open read edge
//! can point at a retired notice.

use std::collections::{BTreeMap, BTreeSet};

use hylla_model::{ChangeSet, Edge, Node, NodeId};
use hylla_storage::{CasDriftCause, CasExpectation, CasIntent, RetireAnchor, StorageError};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    Author, DEVELOPER, WorkEdgeKind, WorkError, WorkGraph, WorkNode, WorkNodeKind, WriteRetry,
    decode, now_rfc3339,
};

/// Where a notice came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeSource {
    /// A terminal's agent, or a command run in one, or the board.
    Terminal,
    /// The app's own agent panel.
    Local,
}

/// What a notice says happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeKind {
    /// An agent waits for the person.
    Attention,
    /// An agent's turn ended.
    Finished,
    /// A command ended with a failing status.
    Error,
    /// A long command ended.
    Command,
    /// A board question waits for an answer.
    Question,
    /// Someone else commented on a board card.
    Comment,
}

impl NoticeKind {
    /// Whether a notice of this kind opens a board item rather than a terminal.
    #[must_use]
    pub fn is_board(self) -> bool {
        matches!(self, Self::Question | Self::Comment)
    }
}

/// What one notice says and points to, as stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoticeRecord {
    /// Where it came from.
    pub source: NoticeSource,
    /// The agent it is about, or the kind of thing for a notice about none.
    pub agent: String,
    /// What happened.
    pub kind: NoticeKind,
    /// The tab and pane it names on the page that wrote it; meaningless on any
    /// other page, which finds the terminal by `session` instead.
    pub tab_id: u32,
    /// See `tab_id`.
    pub leaf_id: u32,
    /// The desktop terminal it is about. Terminal ids never repeat, so this
    /// still names that terminal, or none, after a relaunch.
    pub session: Option<u32>,
    /// The shell that terminal ran when the notice was written, so a phone can
    /// refuse a terminal number handed to another shell since.
    pub shell_pid: Option<u32>,
    /// What the bell row says, for a notice not about one agent.
    pub title: Option<String>,
    /// The board question or comment a board notice opens.
    pub question_id: Option<String>,
    /// The page that wrote it, which alone can trust `tab_id` and `leaf_id`.
    pub origin: Option<String>,
    /// When it was written, RFC 3339 in UTC.
    pub at: String,
    /// The person has seen it.
    pub read: bool,
}

impl NoticeRecord {
    /// Refuses a record that could not say what it is or what it opens.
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

/// A notice to keep. `key` is the caller's, so a page can show the notice at
/// once under the same id it will read back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewNotice {
    /// The notice's own id.
    pub key: Uuid,
    /// See [`NoticeRecord::source`].
    pub source: NoticeSource,
    /// See [`NoticeRecord::agent`].
    pub agent: String,
    /// See [`NoticeRecord::kind`].
    pub kind: NoticeKind,
    /// See [`NoticeRecord::tab_id`].
    pub tab_id: u32,
    /// See [`NoticeRecord::leaf_id`].
    pub leaf_id: u32,
    /// See [`NoticeRecord::session`].
    pub session: Option<u32>,
    /// See [`NoticeRecord::shell_pid`].
    pub shell_pid: Option<u32>,
    /// See [`NoticeRecord::title`].
    pub title: Option<String>,
    /// See [`NoticeRecord::question_id`].
    pub question_id: Option<String>,
    /// See [`NoticeRecord::origin`].
    pub origin: Option<String>,
    /// Written already seen: the person was looking at what it is about.
    pub read: bool,
}

/// One kept notice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// Its node.
    pub id: NodeId,
    /// Its own id, as written.
    pub key: Uuid,
    /// This version of it.
    pub uuid: Uuid,
    /// What it says and points to.
    pub record: NoticeRecord,
}

fn notice_of(node: WorkNode) -> Result<Notice, WorkError> {
    let corrupt = |reason: &str| WorkError::Corrupt {
        id: node.id.clone(),
        reason: reason.to_owned(),
    };
    let record = node
        .notice
        .clone()
        .ok_or_else(|| corrupt("a notice node carries no record"))?;
    let key = node
        .id
        .as_str()
        .rsplit('/')
        .next()
        .and_then(|k| Uuid::parse_str(k).ok())
        .ok_or_else(|| corrupt("a notice's id does not end in its uuid"))?;
    Ok(Notice {
        id: node.id,
        key,
        uuid: node.uuid,
        record,
    })
}

impl WorkGraph {
    fn notice_id(&self, key: Uuid) -> Result<NodeId, WorkError> {
        self.id_for(WorkNodeKind::Notice, &key.to_string())
    }

    /// The notice `key` as it stands, or `None` once cleared.
    async fn notice_row(&self, key: Uuid) -> Result<Option<(Node, WorkNode)>, WorkError> {
        let id = self.notice_id(key)?;
        match self.storage.get_node(&self.scope, &id).await {
            Ok(row) => {
                let node = decode(&row)?;
                if node.kind != WorkNodeKind::Notice {
                    return Err(WorkError::WrongKind {
                        id,
                        expected: WorkNodeKind::Notice,
                        found: node.kind,
                    });
                }
                Ok(Some((row, node)))
            }
            Err(StorageError::NodeNotFound { .. }) => Ok(None),
            Err(other) => Err(other.into()),
        }
    }

    /// Keeps a notice in the bell.
    ///
    /// # Errors
    /// [`WorkError::BadNotice`] before anything is written,
    /// [`WorkError::AlreadyExists`] for a key already used, or storage failure.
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
        let key = new.key.to_string();
        let mut fresh = WorkNode::fresh(
            self.notice_id(new.key)?,
            WorkNodeKind::Notice,
            Author::new(DEVELOPER)?,
            record.agent.clone(),
        );
        fresh.notice = Some(record);
        notice_of(self.insert(fresh, &key, &[]).await?)
    }

    /// Every kept notice, newest first.
    ///
    /// # Errors
    /// A malformed row or storage failure.
    pub async fn notices(&self) -> Result<Vec<Notice>, WorkError> {
        let mut all = self
            .nodes_of(WorkNodeKind::Notice)
            .await?
            .into_iter()
            .map(notice_of)
            .collect::<Result<Vec<_>, _>>()?;
        // RFC 3339 in UTC from one clock sorts as text.
        all.sort_by(|a, b| b.record.at.cmp(&a.record.at).then(b.key.cmp(&a.key)));
        Ok(all)
    }

    /// Marks these notices seen, in one write. One already seen or already
    /// cleared is passed over. Returns how many it marked.
    ///
    /// # Errors
    /// A malformed row, sustained contention, or storage failure.
    pub async fn notices_read(&self, keys: &[Uuid]) -> Result<usize, WorkError> {
        let keys: BTreeSet<Uuid> = keys.iter().copied().collect();
        let retry = WriteRetry::new(self.lock);
        loop {
            let mut revisions = Vec::new();
            for key in &keys {
                let Some((_, node)) = self.notice_row(*key).await? else {
                    continue;
                };
                let Some(record) = node.notice.as_ref().filter(|r| !r.read) else {
                    continue;
                };
                let mut next = node.clone();
                next.notice = Some(NoticeRecord {
                    read: true,
                    ..record.clone()
                });
                next.uuid = Uuid::new_v4();
                revisions.push((node, next));
            }
            let marked = revisions.len();
            if marked == 0 {
                return Ok(0);
            }
            match self.land_revisions(revisions, Vec::new(), None, None).await {
                Ok(()) => return Ok(marked),
                // Another writer read or cleared one first: build it again
                // from what is there now.
                Err(
                    WorkError::Drift { .. } | WorkError::Storage(StorageError::NodeNotFound { .. }),
                ) if retry.again() => {}
                Err(other) => return Err(other),
            }
        }
    }

    /// Takes these notices out of the bell for good, in one write. One already
    /// cleared is passed over. Returns how many it cleared.
    ///
    /// # Errors
    /// A malformed row, sustained contention, or storage failure.
    pub async fn notices_clear(&self, keys: &[Uuid]) -> Result<usize, WorkError> {
        let keys: BTreeSet<Uuid> = keys.iter().copied().collect();
        let retry = WriteRetry::new(self.lock);
        loop {
            let mut rows = Vec::new();
            for key in &keys {
                if let Some((row, _)) = self.notice_row(*key).await? {
                    rows.push(row);
                }
            }
            let Some(first) = rows.first().map(|row| row.core.id.clone()) else {
                return Ok(0);
            };
            let notices = rows.len();
            let mut edges = Vec::new();
            let mut reads = BTreeSet::new();
            for row in &rows {
                for edge in self.open_edges(None, Some(&row.core.id)).await? {
                    if edge.relation_kind.as_deref() == Some(WorkEdgeKind::ReadOf.as_str()) {
                        reads.insert(edge.from.clone());
                        edges.push(edge);
                    }
                }
            }
            for id in reads {
                let row = self.storage.get_node(&self.scope, &id).await?;
                if decode(&row)?.kind != WorkNodeKind::UserRead {
                    return Err(WorkError::BadUserRead {
                        reason: "a read_of source is not a user-read node".to_owned(),
                    });
                }
                rows.push(row);
            }
            let anchors: BTreeMap<NodeId, RetireAnchor> = rows
                .iter()
                .map(|row| {
                    (
                        row.core.id.clone(),
                        RetireAnchor {
                            expected_version_start: row.version.version_start,
                            expected_content_hash: row.core.content_fingerprint(),
                        },
                    )
                })
                .collect();
            let (_, retired) = self
                .land_forward(|at| {
                    let nodes = rows
                        .iter()
                        .map(|row| {
                            Ok(Node {
                                version: row.version.close(at)?,
                                ..row.clone()
                            })
                        })
                        .collect::<Result<Vec<_>, WorkError>>()?;
                    Ok((
                        ChangeSet {
                            scope: self.scope.clone(),
                            evict_file_paths: Vec::new(),
                            nodes,
                            edges: edges
                                .iter()
                                .map(|edge| {
                                    Ok(Edge {
                                        version: edge.version.close(at)?,
                                        ..edge.clone()
                                    })
                                })
                                .collect::<Result<Vec<_>, WorkError>>()?,
                        },
                        CasExpectation {
                            node_id: first.clone(),
                            expected_version_start: anchors[&first].expected_version_start,
                            intent: CasIntent::Retire {
                                anchors: anchors.clone(),
                                claims: BTreeSet::new(),
                                creates: BTreeSet::new(),
                            },
                        },
                    ))
                })
                .await?;
            match retired {
                Ok(_) => return Ok(notices),
                Err(StorageError::CasDrift {
                    cause: CasDriftCause::AnchorDrift | CasDriftCause::TargetAbsent,
                    ..
                }) if retry.again() => {}
                Err(other) => return Err(other.into()),
            }
        }
    }
}
