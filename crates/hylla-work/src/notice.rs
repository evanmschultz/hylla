//! The person's bell: one node per notice, kept until they clear it or open
//! what it points to. Nothing here caps how many are kept.
//!
//! Clearing a notice closes its device actions with it, so no open read edge
//! can point at a retired notice.
//!
//! On a Compact board file a notice is no node: it is one row of the file's
//! notice table, deleted when cleared, and its read mark is a column of that
//! row. Each public call below takes that path first and returns; the node
//! path after it is the Legacy file's.

use std::collections::{BTreeMap, BTreeSet};

use hylla_model::{ChangeSet, Edge, Node, NodeId};
use hylla_storage::{
    BoardFormat, CasDriftCause, CasExpectation, CasIntent, RetireAnchor, StorageError,
};
use hylla_storage_sqlite::{SqliteError, SqliteStorage, WorkNoticeRow};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    Author, DEVELOPER, WorkEdgeKind, WorkError, WorkGraph, WorkNode, WorkNodeKind, WriteRetry,
    decode, now_rfc3339,
};

/// What a Compact board's refusal names when its graph cannot reach the file.
const BELL_NOTICES: &str = "bell notices";

impl NoticeSource {
    /// The code a Compact board's row stores.
    fn code(self) -> i64 {
        match self {
            Self::Terminal => 0,
            Self::Local => 1,
        }
    }

    fn of_code(code: i64) -> Option<Self> {
        match code {
            0 => Some(Self::Terminal),
            1 => Some(Self::Local),
            _ => None,
        }
    }
}

impl NoticeKind {
    /// The code a Compact board's row stores.
    fn code(self) -> i64 {
        match self {
            Self::Attention => 0,
            Self::Finished => 1,
            Self::Error => 2,
            Self::Command => 3,
            Self::Question => 4,
            Self::Comment => 5,
        }
    }

    fn of_code(code: i64) -> Option<Self> {
        match code {
            0 => Some(Self::Attention),
            1 => Some(Self::Finished),
            2 => Some(Self::Error),
            3 => Some(Self::Command),
            4 => Some(Self::Question),
            5 => Some(Self::Comment),
            _ => None,
        }
    }
}

/// The bell's own order: newest first, then by key, on both board formats.
/// Compared as instants: the clock cuts trailing zeros from a fraction, so two
/// times of one second can differ in length and sort wrongly as text. A time
/// that does not parse sorts last.
fn sort_newest_first(all: &mut [Notice]) {
    all.sort_by_cached_key(|n| {
        let at = time::OffsetDateTime::parse(
            &n.record.at,
            &time::format_description::well_known::Rfc3339,
        )
        .ok();
        std::cmp::Reverse((at, n.key))
    });
}

fn row_of(key: Uuid, uuid: Uuid, record: &NoticeRecord) -> WorkNoticeRow {
    WorkNoticeRow {
        key: key.into_bytes(),
        uuid: uuid.to_string(),
        at: record.at.clone(),
        source: record.source.code(),
        kind: record.kind.code(),
        agent: record.agent.clone(),
        tab_id: record.tab_id.into(),
        leaf_id: record.leaf_id.into(),
        session: record.session.map(i64::from),
        shell_pid: record.shell_pid.map(i64::from),
        title: record.title.clone(),
        question_id: record.question_id.clone(),
        origin: record.origin.clone(),
        read: record.read,
    }
}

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

    /// The file a Compact board keeps its notices in, `None` on a Legacy one.
    fn compact_notices(&self) -> Result<Option<&SqliteStorage>, WorkError> {
        match self.format {
            BoardFormat::Legacy => Ok(None),
            BoardFormat::Compact => {
                self.file
                    .as_deref()
                    .map(Some)
                    .ok_or(WorkError::CompactNeedsTheBoardFile {
                        feature: BELL_NOTICES,
                    })
            }
        }
    }

    /// Whether `id` names a notice, which on a Compact board is a row and no
    /// node, so nothing can point at it.
    pub(crate) fn is_compact_notice(&self, id: &NodeId) -> bool {
        self.format == BoardFormat::Compact
            && id.as_str().starts_with(&format!(
                "{}/{}/",
                self.artifact,
                WorkNodeKind::Notice.segment()
            ))
    }

    fn notice_of_row(&self, row: WorkNoticeRow) -> Result<Notice, WorkError> {
        let key = Uuid::from_bytes(row.key);
        let id = self.notice_id(key)?;
        let corrupt = |reason: String| WorkError::Corrupt {
            id: id.clone(),
            reason,
        };
        let uuid = Uuid::parse_str(&row.uuid)
            .map_err(|_| corrupt(format!("its version {:?} is not a uuid", row.uuid)))?;
        let fits = |field: &str, value: i64| {
            u32::try_from(value).map_err(|_| corrupt(format!("its {field} {value} does not fit")))
        };
        let record = NoticeRecord {
            source: NoticeSource::of_code(row.source)
                .ok_or_else(|| corrupt(format!("no source has the code {}", row.source)))?,
            kind: NoticeKind::of_code(row.kind)
                .ok_or_else(|| corrupt(format!("no kind has the code {}", row.kind)))?,
            agent: row.agent,
            tab_id: fits("tab", row.tab_id)?,
            leaf_id: fits("pane", row.leaf_id)?,
            session: row.session.map(|v| fits("terminal", v)).transpose()?,
            shell_pid: row.shell_pid.map(|v| fits("shell", v)).transpose()?,
            title: row.title,
            question_id: row.question_id,
            origin: row.origin,
            at: row.at,
            read: row.read,
        };
        record.check().map_err(|e| corrupt(e.to_string()))?;
        Ok(Notice {
            id,
            key,
            uuid,
            record,
        })
    }

    /// Keeps a notice as its row. A cleared key's row is deleted, so a key is
    /// free again once cleared; the phone's saved add, sent again after the
    /// app was killed, is the one caller that can send a cleared key, card
    /// edge-phone-saved-bell-add-replays-cleared-notice-2026-11-12.
    async fn notice_add_compact(
        &self,
        file: &SqliteStorage,
        key: Uuid,
        record: NoticeRecord,
    ) -> Result<Notice, WorkError> {
        let id = self.notice_id(key)?;
        let uuid = Uuid::new_v4();
        match file.work_notice_insert(&row_of(key, uuid, &record)).await {
            Ok(()) => Ok(Notice {
                id,
                key,
                uuid,
                record,
            }),
            Err(SqliteError::WorkNoticeExists) => Err(WorkError::AlreadyExists { id }),
            Err(other) => Err(StorageError::from(other).into()),
        }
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
        if let Some(file) = self.compact_notices()? {
            return self.notice_add_compact(file, new.key, record).await;
        }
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
        if let Some(file) = self.compact_notices()? {
            let mut all = file
                .work_notices_all()
                .await
                .map_err(StorageError::from)?
                .into_iter()
                .map(|row| self.notice_of_row(row))
                .collect::<Result<Vec<_>, _>>()?;
            sort_newest_first(&mut all);
            return Ok(all);
        }
        let mut all = self
            .nodes_of(WorkNodeKind::Notice)
            .await?
            .into_iter()
            .map(notice_of)
            .collect::<Result<Vec<_>, _>>()?;
        sort_newest_first(&mut all);
        Ok(all)
    }

    /// Marks these notices seen, in one write. One already seen or already
    /// cleared is passed over. Returns how many it marked.
    ///
    /// # Errors
    /// A malformed row, sustained contention, or storage failure.
    pub async fn notices_read(&self, keys: &[Uuid]) -> Result<usize, WorkError> {
        if let Some(file) = self.compact_notices()? {
            let marks: Vec<([u8; 16], String)> = keys
                .iter()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .map(|key| (key.into_bytes(), Uuid::new_v4().to_string()))
                .collect();
            return Ok(file
                .work_notices_mark_read(&marks)
                .await
                .map_err(StorageError::from)?);
        }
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
        // A clear deletes the row, which frees its key for an add again; card
        // edge-phone-saved-bell-add-replays-cleared-notice-2026-11-12.
        if let Some(file) = self.compact_notices()? {
            let keys: Vec<[u8; 16]> = keys
                .iter()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .map(|key| key.into_bytes())
                .collect();
            return Ok(file
                .work_notices_delete(&keys)
                .await
                .map_err(StorageError::from)?);
        }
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
                                absent: BTreeSet::new(),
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

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCES: [NoticeSource; 2] = [NoticeSource::Terminal, NoticeSource::Local];
    const KINDS: [NoticeKind; 6] = [
        NoticeKind::Attention,
        NoticeKind::Finished,
        NoticeKind::Error,
        NoticeKind::Command,
        NoticeKind::Question,
        NoticeKind::Comment,
    ];

    /// A variant added without a place in the lists above fails to compile here.
    #[allow(dead_code)]
    fn listed(source: NoticeSource, kind: NoticeKind) {
        match source {
            NoticeSource::Terminal | NoticeSource::Local => {}
        }
        match kind {
            NoticeKind::Attention
            | NoticeKind::Finished
            | NoticeKind::Error
            | NoticeKind::Command
            | NoticeKind::Question
            | NoticeKind::Comment => {}
        }
    }

    /// Every source and kind has its own code, inside the range the Compact
    /// table's CHECK admits, and reads back as itself; no other code reads.
    #[test]
    fn every_source_and_kind_round_trips_through_its_code() {
        let sources: Vec<i64> = SOURCES.iter().map(|s| s.code()).collect();
        assert_eq!(sources, vec![0, 1]);
        for source in SOURCES {
            assert_eq!(NoticeSource::of_code(source.code()), Some(source));
        }
        let kinds: Vec<i64> = KINDS.iter().map(|k| k.code()).collect();
        assert_eq!(kinds, vec![0, 1, 2, 3, 4, 5]);
        for kind in KINDS {
            assert_eq!(NoticeKind::of_code(kind.code()), Some(kind));
        }
        for code in [-1, 2, i64::MAX] {
            assert_eq!(NoticeSource::of_code(code), None, "{code}");
        }
        for code in [-1, 6, i64::MIN] {
            assert_eq!(NoticeKind::of_code(code), None, "{code}");
        }
    }

    fn kept_at(at: String, key: Uuid) -> Notice {
        Notice {
            id: serde_json::from_str(&format!("\"hylla.work@main/notice/{key}\""))
                .expect("node id"),
            key,
            uuid: Uuid::new_v4(),
            record: NoticeRecord {
                source: NoticeSource::Terminal,
                agent: "claude".to_owned(),
                kind: NoticeKind::Finished,
                tab_id: 0,
                leaf_id: 0,
                session: None,
                shell_pid: None,
                title: None,
                question_id: None,
                origin: None,
                at,
                read: false,
            },
        }
    }

    /// The clock writes a time with its trailing zeros cut, so two times
    /// within one second can differ in length and their text order is not
    /// their time order. Each case's older notice has the larger key, so a
    /// sort that missed the time would put it first.
    #[test]
    fn notices_sort_newest_first_by_time_not_by_text() {
        let at = |nanos: u32| {
            time::OffsetDateTime::new_utc(
                time::Date::from_calendar_date(2026, time::Month::December, 1).expect("date"),
                time::Time::from_hms_nano(10, 0, 0, nanos).expect("time"),
            )
            .format(&time::format_description::well_known::Rfc3339)
            .expect("format")
        };
        assert!(
            at(123_450_000).ends_with(":00.12345Z"),
            "the clock cuts zeros"
        );
        for (case, older, newer) in [
            ("a whole second, then half a second on", 0, 500_000_000),
            ("a microsecond that ends in zero", 123_450_000, 123_457_000),
            ("one nanosecond apart", 100, 101),
        ] {
            let (older_key, newer_key) = (Uuid::max(), Uuid::nil());
            let mut all = vec![kept_at(at(older), older_key), kept_at(at(newer), newer_key)];
            sort_newest_first(&mut all);
            let keys: Vec<Uuid> = all.iter().map(|n| n.key).collect();
            assert_eq!(keys, vec![newer_key, older_key], "{case}");
        }
        // One instant: the larger key first, the same on every read.
        let mut all = vec![kept_at(at(7), Uuid::nil()), kept_at(at(7), Uuid::max())];
        sort_newest_first(&mut all);
        assert_eq!(all[0].key, Uuid::max());
    }
}
