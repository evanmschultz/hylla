//! Declared preservation for archive cleanup, planned at one graph snapshot.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use futures::TryStreamExt;
use hylla_model::{
    ChangeSet, Edge, EdgeQuery, Node, NodeId, NodeQuery, Scope, SnapshotPredicate, SnapshotWindow,
};
use hylla_storage::{CasExpectation, CasIntent, RetireAnchor};
use serde::{Deserialize, Serialize};

use crate::assignment::is_duty_edge_to_its_card;
use crate::{Author, WorkEdgeKind, WorkError, WorkGraph, WorkNode, WorkNodeKind};

#[cfg(test)]
#[path = "archive_purge_tests.rs"]
mod tests;

fn unchanged_parent(path: &std::path::Path) -> std::io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| std::io::Error::other("path has no parent"))?;
    let metadata = std::fs::symlink_metadata(parent)?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() || parent.canonicalize()? != parent {
        return Err(std::io::Error::other(
            "attachment parent is symlinked or changed; no paths changed",
        ));
    }
    Ok(())
}

fn rename_without_replace(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    unchanged_parent(from)?;
    unchanged_parent(to)?;
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::ffi::OsStrExt;
        let from = std::ffi::CString::new(from.as_os_str().as_bytes())?;
        let to = std::ffi::CString::new(to.as_os_str().as_bytes())?;
        // Both C strings live through the call; exclusive rename never replaces a file.
        let result = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) };
        if result == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::ffi::OsStrExt;
        let from = std::ffi::CString::new(from.as_os_str().as_bytes())?;
        let to = std::ffi::CString::new(to.as_os_str().as_bytes())?;
        // Paths are NUL-terminated and owned; NOREPLACE keeps a competing writer's bytes.
        let result = unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                from.as_ptr(),
                libc::AT_FDCWD,
                to.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        if result == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        // Unsupported targets retain bytes; no non-exclusive rename fallback is safe.
        let _paths = (from, to);
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "exclusive quarantine rename is not supported on this platform; bytes retained",
        ))
    }
}

/// Which writers and ruling sources an archive cleanup must preserve.
#[derive(Debug, Clone)]
pub struct ArchivePurgePolicy {
    authors: Vec<Author>,
    commenters: Vec<Author>,
    keys: Vec<String>,
    private_columns: BTreeSet<String>,
    declaration: Option<hylla_settings::ArchivePurgeDeclaration>,
}

/// A malformed preservation declaration refuses planning before any write.
#[derive(Debug, thiserror::Error)]
pub enum ArchivePurgePolicyError {
    /// A writer name is not a valid work identity.
    #[error("invalid preserved author: {0}")]
    Author(#[from] WorkError),
    /// A commenter name is not a valid work identity.
    #[error("invalid preserved commenter: {0}")]
    Commenter(WorkError),
    /// An empty or padded key cannot identify a ruling source exactly.
    #[error("preserved card key must be non-empty and have no surrounding whitespace")]
    Key,
    /// A cleanup without protected writers is not an authorized preservation policy.
    #[error("archive purge requires at least one protected author")]
    NoAuthors,
}

impl ArchivePurgePolicy {
    /// Checks preservation declarations without accessing the graph.
    ///
    /// # Errors
    /// Invalid writer names or empty/padded keys.
    pub fn new(authors: Vec<String>, keys: Vec<String>) -> Result<Self, ArchivePurgePolicyError> {
        if authors.is_empty() {
            return Err(ArchivePurgePolicyError::NoAuthors);
        }
        let authors = authors
            .into_iter()
            .map(Author::new)
            .collect::<Result<Vec<_>, _>>()?;
        if keys.iter().any(|key| key.is_empty() || key.trim() != key) {
            return Err(ArchivePurgePolicyError::Key);
        }
        Ok(Self {
            authors,
            commenters: Vec::new(),
            keys,
            private_columns: BTreeSet::new(),
            declaration: None,
        })
    }

    /// Planning requires the user's explicit preservation choices.
    #[must_use]
    pub fn with_declaration(
        mut self,
        declaration: hylla_settings::ArchivePurgeDeclaration,
    ) -> Self {
        self.declaration = Some(declaration);
        self
    }

    /// Thread participation protects a card only when separately declared.
    ///
    /// # Errors
    /// Invalid writer names.
    pub fn with_commenters(
        mut self,
        commenters: Vec<String>,
    ) -> Result<Self, ArchivePurgePolicyError> {
        self.commenters = commenters
            .into_iter()
            .map(Author::new)
            .collect::<Result<_, _>>()
            .map_err(ArchivePurgePolicyError::Commenter)?;
        Ok(self)
    }

    /// Private-column cards are retained without exposing their keys in reports.
    #[must_use]
    pub fn with_private_columns(mut self, columns: BTreeSet<String>) -> Self {
        self.private_columns = columns;
        self
    }
}

/// One card a dry run preserves, with every applicable reason.
#[derive(Debug, Clone, Serialize)]
pub struct ArchivePurgeKept {
    /// Caller-stable card key.
    pub key: String,
    /// Why this card must remain open.
    pub reasons: Vec<String>,
}

/// The exact card selection at one pinned graph snapshot.
#[derive(Clone, Serialize)]
pub struct ArchivePurgePlan {
    /// Cards selected for temporal deletion, in key order.
    pub delete_keys: Vec<String>,
    /// Cards left open, in key order.
    pub kept: Vec<ArchivePurgeKept>,
    /// Preservation declarations that matched no card; execution refuses them.
    pub unmatched_keys: Vec<String>,
    /// Disabled preservation rules that conflict with graph integrity or caller privacy.
    pub conflicts: Vec<String>,
    /// Digest of the exact selected card keys for reviewed execution.
    pub selection_hash: String,
    #[serde(skip)]
    scope: Scope,
    #[serde(skip)]
    storage: std::sync::Arc<dyn hylla_storage::Storage>,
    #[serde(skip)]
    rows: Vec<Node>,
    #[serde(skip)]
    edges: Vec<Edge>,
    #[serde(skip)]
    cards_closed: usize,
    /// Kept drafts on the selected cards, closed with them.
    #[serde(skip)]
    draft_rows: Vec<Node>,
    /// Drafts on the selected cards with no row at the pin, which must still
    /// have none when the purge writes.
    #[serde(skip)]
    draft_absent: BTreeSet<NodeId>,
}

/// The committed result of one archive purge.
#[derive(Debug, Clone, Serialize)]
pub struct ArchivePurgeResult {
    /// Number of board cards closed in the transaction.
    pub cards_closed: usize,
    /// A journal failure after the rows closed. The journal lands in the
    /// purge's own write, so a landed purge reports none.
    pub journal_error: Option<String>,
}

/// A durable cleanup request whose attachment records have all closed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttachmentCleanup {
    /// Durable journal identity.
    pub id: NodeId,
    /// Files recorded before the graph transaction; byte ownership is checked at cleanup.
    pub files: Vec<crate::AttachmentFile>,
    nodes: Vec<NodeId>,
    versions: BTreeMap<NodeId, uuid::Uuid>,
    #[serde(default)]
    retired_at: Option<i64>,
    #[serde(skip)]
    awaiting_retire: bool,
    #[serde(skip)]
    targets_closed: bool,
    #[serde(default)]
    moves: BTreeMap<String, String>,
    #[serde(skip)]
    loaded_version: Option<uuid::Uuid>,
}

/// A cleanup cannot proceed when its graph or declaration cannot be read.
#[derive(Debug, thiserror::Error)]
pub enum AttachmentCleanupError {
    /// Work graph failure.
    #[error(transparent)]
    Work(#[from] WorkError),
    /// Declared folder lookup failed.
    #[error(transparent)]
    Settings(#[from] hylla_settings::SettingsError),
    /// The project path cannot identify a declared folder.
    #[error("cleanup project must be an absolute UTF-8 path")]
    Project,
}

/// File cleanup reports every quarantined path and every refused path.
#[derive(Debug, Clone, Serialize)]
pub struct AttachmentCleanupResult {
    /// Original and quarantine paths; bytes remain recoverable.
    pub quarantined: Vec<(String, String)>,
    /// Files retained, with the reason they cannot be removed safely.
    pub retained: Vec<(String, String)>,
    /// Original project files intentionally left at their source paths.
    pub originals: Vec<String>,
}

impl WorkGraph {
    /// Rechecks ownership before moving committed cleanup bytes to quarantine.
    ///
    /// # Errors
    /// Storage failures; per-file failures remain in the report for retry.
    pub async fn cleanup_purged_attachments(
        &self,
        settings: &hylla_settings::SettingsDb,
        project: &std::path::Path,
    ) -> Result<AttachmentCleanupResult, AttachmentCleanupError> {
        self.quarantine_with_observer(settings, project, || std::future::ready(Ok(())))
            .await
    }

    async fn quarantine_with_observer<F, Fut>(
        &self,
        settings: &hylla_settings::SettingsDb,
        project: &std::path::Path,
        mut after_move: F,
    ) -> Result<AttachmentCleanupResult, AttachmentCleanupError>
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = Result<(), WorkError>>,
    {
        let project_name = project
            .to_str()
            .filter(|_| project.is_absolute())
            .ok_or(AttachmentCleanupError::Project)?;
        let folders = crate::new_file::declared_attachment_folders(settings, project_name).await?;
        let mut result = AttachmentCleanupResult {
            quarantined: Vec::new(),
            retained: Vec::new(),
            originals: Vec::new(),
        };
        for mut record in self.pending_attachment_cleanup().await? {
            if record.awaiting_retire {
                let reason = if record.targets_closed {
                    "Retire landed, confirm failed or another run closed the targets"
                } else {
                    "awaiting Retire, or crashed before Retire"
                };
                result.retained.push((
                    record.id.to_string(),
                    format!(
                        "{reason}; target UUIDs: {:?}; nothing moved",
                        record.versions
                    ),
                ));
                continue;
            }
            let mut complete = true;
            let files = record.files.clone();
            for file in &files {
                let path = std::path::Path::new(file.path());
                if matches!(
                    file.pinned(),
                    Some(
                        crate::LinkPin::Git { .. }
                            | crate::LinkPin::Content {
                                copied_from: None,
                                ..
                            }
                    )
                ) {
                    result.originals.push(file.path().into());
                    continue;
                }
                if let Some(destination) = record.moves.get(file.path()) {
                    let destination = std::path::Path::new(destination);
                    let directory = destination.parent();
                    let valid = destination.file_name().is_some_and(|name| name == "bytes")
                        && directory.is_some_and(|directory| {
                            directory.parent() == path.parent()
                                && directory
                                    .file_name()
                                    .and_then(|name| name.to_str())
                                    .and_then(|name| name.strip_prefix(".hylla-quarantine-"))
                                    .is_some_and(|suffix| uuid::Uuid::parse_str(suffix).is_ok())
                                && std::fs::symlink_metadata(directory).is_ok_and(|metadata| {
                                    metadata.is_dir() && !metadata.file_type().is_symlink()
                                })
                        });
                    if !valid {
                        result.retained.push((
                            file.path().into(),
                            "invalid or replaced quarantine destination; no paths changed".into(),
                        ));
                        complete = false;
                        continue;
                    }
                }
                let allowed = folders.inside().iter().any(|folder| {
                    let folder = project.join(folder);
                    crate::new_file::own_folder_refusal(project, &folder).is_none()
                        && folder
                            .canonicalize()
                            .is_ok_and(|folder| path.starts_with(folder))
                });
                if !allowed {
                    result.retained.push((
                        file.path().into(),
                        "not inside the project's declared attachments folder".into(),
                    ));
                    complete = false;
                    continue;
                }
                let head = self.head().await?;
                let mut referenced = false;
                for id in head.ids_of(WorkNodeKind::Attachment) {
                    if head
                        .node(&id)?
                        .attachment
                        .is_some_and(|live| live.path() == file.path())
                    {
                        referenced = true;
                    }
                }
                if referenced {
                    let mut reason = "an open attachment still names this path".to_owned();
                    if !path.exists()
                        && let Some(destination) = record.moves.get(file.path())
                    {
                        match rename_without_replace(std::path::Path::new(destination), path) {
                            Ok(()) => reason.push_str("; restored from quarantine"),
                            Err(error) => reason.push_str(&format!(
                                "; restore refused: {error}; bytes retained at {destination}"
                            )),
                        }
                    }
                    result.retained.push((file.path().into(), reason));
                    complete = false;
                    continue;
                }
                // The read bound must include empty files; max(1) makes this nonzero by construction.
                let policy = crate::AttachPolicy::new(
                    std::num::NonZeroU64::new(file.size().max(1)).expect("nonzero size"),
                );
                if let Some(destination) = record.moves.get(file.path())
                    && !path.exists()
                {
                    match crate::AttachmentFile::probe(
                        std::path::Path::new(destination),
                        None,
                        &policy,
                    ) {
                        Ok(moved) if moved.sha256() == file.sha256() => continue,
                        Ok(_) => result.retained.push((
                            file.path().into(),
                            "quarantine bytes do not match the record".into(),
                        )),
                        Err(error) => result
                            .retained
                            .push((file.path().into(), error.to_string())),
                    }
                    complete = false;
                    continue;
                }
                if let Err(error) = file.read_verified(&policy) {
                    result
                        .retained
                        .push((file.path().into(), error.to_string()));
                    complete = false;
                    continue;
                }
                let destination = if let Some(destination) = record.moves.get(file.path()) {
                    std::path::PathBuf::from(destination)
                } else {
                    let Some(parent) = path.parent() else {
                        result.retained.push((
                            file.path().into(),
                            "attachment path has no parent; bytes retained".into(),
                        ));
                        complete = false;
                        continue;
                    };
                    let quarantine =
                        parent.join(format!(".hylla-quarantine-{}", uuid::Uuid::new_v4()));
                    if let Err(error) =
                        unchanged_parent(path).and_then(|()| std::fs::create_dir(&quarantine))
                    {
                        result
                            .retained
                            .push((file.path().into(), error.to_string()));
                        complete = false;
                        continue;
                    }
                    let destination = quarantine.join("bytes");
                    record.moves.insert(
                        file.path().into(),
                        destination.to_string_lossy().into_owned(),
                    );
                    self.save_attachment_cleanup(&mut record).await?;
                    destination
                };
                if destination.exists() {
                    result.retained.push((
                        file.path().into(),
                        "both original and quarantine paths exist; neither was changed".into(),
                    ));
                    complete = false;
                    continue;
                }
                if let Err(error) = rename_without_replace(path, &destination) {
                    result
                        .retained
                        .push((file.path().into(), error.to_string()));
                    complete = false;
                    continue;
                }
                after_move().await?;
                let moved = crate::AttachmentFile::probe(&destination, None, &policy);
                let head = self.head().await?;
                let mut live_reference = false;
                for id in head.ids_of(WorkNodeKind::Attachment) {
                    if head
                        .node(&id)?
                        .attachment
                        .is_some_and(|live| live.path() == file.path())
                    {
                        live_reference = true;
                    }
                }
                let matches = moved
                    .as_ref()
                    .is_ok_and(|moved| moved.sha256() == file.sha256());
                if live_reference || !matches {
                    let reason = if live_reference {
                        "a live attachment appeared during the move"
                    } else {
                        "bytes changed during the move"
                    };
                    if path.exists() {
                        result.retained.push((
                            file.path().into(),
                            format!(
                                "{reason}; original path occupied, bytes retained at {}",
                                destination.display()
                            ),
                        ));
                    } else if let Err(error) = rename_without_replace(&destination, path) {
                        result.retained.push((
                            file.path().into(),
                            format!(
                                "{reason}; restore failed: {error}; bytes at {}",
                                destination.display()
                            ),
                        ));
                    } else {
                        result
                            .retained
                            .push((file.path().into(), format!("{reason}; restored")));
                    }
                    complete = false;
                    continue;
                }
                result.quarantined.push((
                    file.path().into(),
                    destination.to_string_lossy().into_owned(),
                ));
            }
            if complete {
                self.close_attachment_cleanup(&record).await?;
            }
        }
        Ok(result)
    }

    async fn save_attachment_cleanup(
        &self,
        record: &mut AttachmentCleanup,
    ) -> Result<(), WorkError> {
        let mut node = self.node(&record.id).await?;
        node.uuid = record.loaded_version.ok_or_else(|| WorkError::Corrupt {
            id: record.id.clone(),
            reason: "cleanup journal lacks its loaded version".into(),
        })?;
        let body = serde_json::to_string(record).map_err(|error| WorkError::Corrupt {
            id: record.id.clone(),
            reason: format!("encode attachment cleanup move: {error}"),
        })?;
        let saved = self.advance(&node, &[], |next| next.body = body).await?;
        record.loaded_version = Some(saved.uuid);
        Ok(())
    }

    async fn close_attachment_cleanup(&self, record: &AttachmentCleanup) -> Result<(), WorkError> {
        let id = &record.id;
        let current = self.node(id).await?;
        if record.loaded_version != Some(current.uuid) {
            return Err(WorkError::Drift {
                id: id.clone(),
                expected: record.loaded_version.unwrap_or(uuid::Uuid::nil()),
                what: "another cleanup writer changed the journal".into(),
            });
        }
        let head = self.head().await?;
        let row = head.row_of(id)?.clone();
        if record.loaded_version != Some(crate::decode(&row)?.uuid) {
            return Err(WorkError::Drift {
                id: id.clone(),
                expected: record.loaded_version.unwrap_or(uuid::Uuid::nil()),
                what: "another cleanup writer changed the journal".into(),
            });
        }
        let (_, landed) = self
            .land_forward(|at| {
                Ok((
                    ChangeSet {
                        scope: self.scope.clone(),
                        evict_file_paths: Vec::new(),
                        edges: Vec::new(),
                        nodes: vec![Node {
                            version: row.version.close(at)?,
                            ..row.clone()
                        }],
                    },
                    CasExpectation {
                        node_id: id.clone(),
                        expected_snapshot_start: row.version.snapshot_start,
                        intent: CasIntent::Retire {
                            anchors: BTreeMap::from([(
                                id.clone(),
                                RetireAnchor {
                                    expected_snapshot_start: row.version.snapshot_start,
                                    expected_content_hash: row.core.content_fingerprint(),
                                },
                            )]),
                            absent: BTreeSet::new(),
                            creates: BTreeSet::new(),
                        },
                    },
                ))
            })
            .await?;
        landed?;
        Ok(())
    }

    /// Lists committed file cleanup requests, including after a restart.
    ///
    /// # Errors
    /// Storage or malformed journal records.
    pub async fn pending_attachment_cleanup(&self) -> Result<Vec<AttachmentCleanup>, WorkError> {
        let head = self.head().await?;
        let mut pending = Vec::new();
        for id in head.ids_of(WorkNodeKind::AttachmentCleanup) {
            let node = head.node(&id)?;
            let mut record: AttachmentCleanup =
                serde_json::from_str(&node.body).map_err(|error| WorkError::Corrupt {
                    id: id.clone(),
                    reason: format!("attachment cleanup journal: {error}"),
                })?;
            record.loaded_version = Some(node.uuid);
            if record.id != id || record.nodes.is_empty() || record.files.is_empty() {
                return Err(WorkError::Corrupt {
                    id: id.clone(),
                    reason: "cleanup journal identity or target set is invalid".into(),
                });
            }
            let mut committed = true;
            for target in &record.nodes {
                match head.row_of(target) {
                    Ok(_) => committed = false,
                    Err(WorkError::Storage(hylla_storage::StorageError::NodeNotFound {
                        ..
                    })) => {}
                    Err(error) => return Err(error),
                }
            }
            record.targets_closed = committed;
            record.awaiting_retire = !committed || record.retired_at.is_none();
            pending.push(record);
        }
        Ok(pending)
    }

    /// Executes the exact selection of a pinned plan.
    ///
    /// # Errors
    /// Storage or concurrent graph changes.
    pub async fn execute_archive_purge(
        &self,
        plan: &ArchivePurgePlan,
    ) -> Result<ArchivePurgeResult, WorkError> {
        if plan.scope != self.scope || !std::sync::Arc::ptr_eq(&plan.storage, &self.storage) {
            return Err(WorkError::Corrupt {
                id: plan
                    .rows
                    .first()
                    .map(|row| row.core.id.clone())
                    .unwrap_or(self.id_for(WorkNodeKind::Card, "archive-purge")?),
                reason: "archive purge plan belongs to a different work scope".into(),
            });
        }
        if !plan.conflicts.is_empty() {
            return Err(WorkError::Corrupt {
                id: self.id_for(WorkNodeKind::Card, "archive-purge")?,
                reason: format!(
                    "archive purge policy conflicts: {:?}; nothing was deleted",
                    plan.conflicts
                ),
            });
        }
        if !plan.unmatched_keys.is_empty() {
            return Err(WorkError::Corrupt {
                id: self.id_for(WorkNodeKind::Card, "archive-purge")?,
                reason: format!(
                    "unmatched preservation keys: {:?}; nothing was deleted",
                    plan.unmatched_keys
                ),
            });
        }
        let Some(first) = plan.rows.first() else {
            return Ok(ArchivePurgeResult {
                cards_closed: 0,
                journal_error: None,
            });
        };
        let rows: Vec<Node> = plan.rows.iter().chain(&plan.draft_rows).cloned().collect();
        let files = plan
            .rows
            .iter()
            .map(crate::decode)
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .filter_map(|node| node.attachment)
            .collect::<Vec<_>>();
        // The cleanup journal lands in the purge's own write, marked retired
        // there, so a refused purge leaves no journal and a landed one never
        // waits on a second write to confirm it.
        let journal = if files.is_empty() {
            None
        } else {
            let key = uuid::Uuid::new_v4().to_string();
            let id = self.id_for(WorkNodeKind::AttachmentCleanup, &key)?;
            let record = AttachmentCleanup {
                id: id.clone(),
                files,
                moves: BTreeMap::new(),
                loaded_version: None,
                retired_at: None,
                awaiting_retire: false,
                targets_closed: true,
                nodes: plan.rows.iter().map(|row| row.core.id.clone()).collect(),
                versions: plan
                    .rows
                    .iter()
                    .map(|row| crate::decode(row).map(|node| (node.id, node.uuid)))
                    .collect::<Result<_, _>>()?,
            };
            let node = WorkNode::fresh(
                id,
                WorkNodeKind::AttachmentCleanup,
                self.identified(Author::new("archive-cleanup")?).await?,
                String::new(),
            );
            Some((record, node, key))
        };
        let created: BTreeSet<NodeId> = journal
            .iter()
            .map(|(record, _, _)| record.id.clone())
            .collect();
        let anchors: BTreeMap<NodeId, RetireAnchor> = rows
            .iter()
            .map(|row| {
                (
                    row.core.id.clone(),
                    RetireAnchor {
                        expected_snapshot_start: row.version.snapshot_start,
                        expected_content_hash: row.core.content_fingerprint(),
                    },
                )
            })
            .collect();
        let landing = self
            .land_forward(|at| {
                let mut nodes = rows
                    .iter()
                    .map(|row| {
                        Ok(Node {
                            version: row.version.close(at)?,
                            ..row.clone()
                        })
                    })
                    .collect::<Result<Vec<_>, WorkError>>()?;
                if let Some((record, node, key)) = &journal {
                    let record = AttachmentCleanup {
                        retired_at: Some(at.value()),
                        ..record.clone()
                    };
                    let node = WorkNode {
                        body: serde_json::to_string(&record).map_err(|error| {
                            WorkError::Corrupt {
                                id: record.id.clone(),
                                reason: format!("encode attachment cleanup: {error}"),
                            }
                        })?,
                        ..node.clone()
                    };
                    nodes.push(self.row(&node, key, SnapshotWindow::open(at))?);
                }
                let edges = plan
                    .edges
                    .iter()
                    .map(|edge| {
                        Ok(Edge {
                            version: edge.version.close(at)?,
                            ..edge.clone()
                        })
                    })
                    .collect::<Result<Vec<_>, WorkError>>()?;
                Ok((
                    ChangeSet {
                        scope: self.scope.clone(),
                        evict_file_paths: Vec::new(),
                        nodes,
                        edges,
                    },
                    CasExpectation {
                        node_id: first.core.id.clone(),
                        expected_snapshot_start: first.version.snapshot_start,
                        intent: CasIntent::Retire {
                            anchors: anchors.clone(),
                            absent: plan.draft_absent.clone(),
                            creates: created.clone(),
                        },
                    },
                ))
            })
            .await;
        let (_, landed) = landing?;
        // A duty first written on a planned card since the plan opened an edge
        // into it that this write does not close, so storage refuses the write
        // and its own drift words are the answer; nothing is removed. A rare
        // edge. Fix once the feature is built; card
        // edge-a-duty-set-between-a-purges-plan-and-its-write-makes-the-purge-drift-2026-11-17.
        landed?;
        Ok(ArchivePurgeResult {
            cards_closed: plan.cards_closed,
            journal_error: None,
        })
    }

    /// Plans archive cleanup without writing a row or touching a file.
    ///
    /// # Errors
    /// Storage or malformed work rows.
    pub async fn plan_archive_purge(
        &self,
        policy: &ArchivePurgePolicy,
    ) -> Result<ArchivePurgePlan, WorkError> {
        use hylla_settings::ArchiveKeepRule as Rule;
        let purge_id = self.id_for(WorkNodeKind::Card, "archive-purge")?;
        let declaration = policy
            .declaration
            .as_ref()
            .ok_or_else(|| WorkError::Corrupt {
                id: purge_id.clone(),
                reason: "missing board.archive_purge declaration; nothing was deleted".into(),
            })?;
        let enabled = |rule| declaration.keep_rules.contains(&rule);
        let head = self.head().await?;
        let mut protected_history = BTreeMap::<NodeId, BTreeSet<String>>::new();
        if !policy.authors.is_empty() {
            let mut rows = self.storage.nodes(NodeQuery {
                scope: Some(self.scope.clone()),
                kinds: [
                    WorkNodeKind::Card,
                    WorkNodeKind::Comment,
                    WorkNodeKind::Question,
                    WorkNodeKind::Answer,
                    WorkNodeKind::Outcome,
                ]
                .into_iter()
                .map(|kind| kind.as_str().into())
                .collect(),
                snapshot: Some(SnapshotPredicate::AtOrBefore(head.at())),
                ..NodeQuery::default()
            });
            while let Some(row) = rows.try_next().await? {
                let version = crate::decode(&row)?;
                let writers = if version.kind == WorkNodeKind::Card {
                    &policy.authors
                } else {
                    &policy.commenters
                };
                let rule = if version.kind == WorkNodeKind::Card {
                    Rule::HistoricalAuthor
                } else {
                    Rule::Commenter
                };
                if enabled(rule)
                    && writers
                        .iter()
                        .any(|author| author.as_str() == version.author.as_str())
                {
                    protected_history
                        .entry(version.id)
                        .or_default()
                        .insert(version.author.as_str().to_owned());
                }
            }
        }
        let mut plan = ArchivePurgePlan {
            delete_keys: Vec::new(),
            kept: Vec::new(),
            unmatched_keys: Vec::new(),
            conflicts: Vec::new(),
            selection_hash: String::new(),
            scope: self.scope.clone(),
            storage: std::sync::Arc::clone(&self.storage),
            rows: Vec::new(),
            edges: Vec::new(),
            cards_closed: 0,
            draft_rows: Vec::new(),
            draft_absent: BTreeSet::new(),
        };
        let mut owners = BTreeMap::<NodeId, BTreeSet<NodeId>>::new();
        let mut members = BTreeMap::<NodeId, BTreeSet<NodeId>>::new();
        for card in head.ids_of(WorkNodeKind::Card) {
            let mut pending = VecDeque::from([card.clone()]);
            let mut seen = BTreeSet::new();
            while let Some(id) = pending.pop_front() {
                if !seen.insert(id.clone()) {
                    continue;
                }
                owners.entry(id.clone()).or_default().insert(card.clone());
                for kind in [
                    WorkEdgeKind::On,
                    WorkEdgeKind::Answers,
                    WorkEdgeKind::AttachedTo,
                    WorkEdgeKind::ReceiptOf,
                    WorkEdgeKind::ReadOf,
                ] {
                    pending.extend(head.sources_into(&id, kind));
                }
            }
            members.insert(card, seen);
        }
        let mut matched_keys = BTreeSet::new();
        let mut kept = BTreeMap::<NodeId, ArchivePurgeKept>::new();
        let mut cards = BTreeMap::<NodeId, String>::new();
        for id in head.ids_of(WorkNodeKind::Card) {
            let card = head.node(&id)?;
            if card.column.is_none() {
                continue;
            }
            if card.column.as_ref().is_some_and(|column| {
                policy.private_columns.contains(column)
                    && !declaration.private_columns.contains(column)
            }) {
                return Err(WorkError::Corrupt {
                    id: purge_id.clone(),
                    reason: "archive purge policy conflict: private_columns omits an inaccessible column; nothing was deleted".into(),
                });
            }
            let key = head.key(&id)?.to_owned();
            let mut reasons = Vec::new();
            if !card.archived {
                reasons.push(
                    if enabled(Rule::Live) {
                        "live"
                    } else {
                        "archived-only scope"
                    }
                    .to_owned(),
                );
            }
            if card
                .column
                .as_ref()
                .is_some_and(|column| declaration.private_columns.contains(column))
            {
                reasons.push("private column".into());
            }
            if let Some(authors) = protected_history.get(&id) {
                reasons.extend(
                    authors
                        .iter()
                        .map(|author| format!("preserved historical author {author}")),
                );
            }
            if let Some(thread) = members.get(&id) {
                for member in thread {
                    let entry = head.node(member)?;
                    if entry.kind.is_entry()
                        && let Some(authors) = protected_history.get(member)
                    {
                        reasons.extend(
                            authors
                                .iter()
                                .map(|author| format!("preserved thread author {author}")),
                        );
                    }
                }
            }
            for preserved in &policy.keys {
                let prefix = preserved.len() == 8
                    && preserved.bytes().all(|byte| byte.is_ascii_hexdigit())
                    && key
                        .get(..8)
                        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(preserved));
                if key == *preserved || prefix {
                    matched_keys.insert(preserved.clone());
                    if enabled(Rule::PreservedKeys) {
                        reasons.push(format!("preserved key {preserved}"));
                    }
                }
            }
            cards.insert(id.clone(), key.clone());
            if !reasons.is_empty() {
                kept.insert(id, ArchivePurgeKept { key, reasons });
            }
        }
        let all_edges: Vec<Edge> = self
            .storage
            .edges(EdgeQuery {
                scope: Some(self.scope.clone()),
                snapshot: Some(SnapshotPredicate::At(head.at())),
                ..EdgeQuery::default()
            })
            .try_collect()
            .await?;
        for edge in &all_edges {
            // A duty's edge to its own card is the card's: it holds nothing open.
            if is_duty_edge_to_its_card(edge) {
                continue;
            }
            let external = owners
                .get(&edge.from)
                .is_none_or(|sources| sources.iter().any(|source| !cards.contains_key(source)));
            if enabled(Rule::Linked)
                && external
                && let Some(targets) = owners.get(&edge.to)
            {
                for target in targets {
                    if let Some(key) = cards.get(target) {
                        kept.entry(target.clone())
                            .or_insert_with(|| ArchivePurgeKept {
                                key: key.clone(),
                                reasons: vec!["referenced by an external open node".into()],
                            });
                    }
                }
            }
        }
        let mut key_index = BTreeMap::<String, Vec<NodeId>>::new();
        for (id, key) in &cards {
            key_index.entry(key.clone()).or_default().push(id.clone());
            if let Some(prefix) = key
                .get(..8)
                .filter(|prefix| prefix.bytes().all(|byte| byte.is_ascii_hexdigit()))
            {
                key_index
                    .entry(prefix.to_ascii_lowercase())
                    .or_default()
                    .push(id.clone());
            }
        }
        let mut pending: VecDeque<NodeId> = kept.keys().cloned().collect();
        while let Some(card) = pending.pop_front() {
            for child in head.sources_into(&card, WorkEdgeKind::ChildOf) {
                if enabled(Rule::Child)
                    && let Some(key) = cards.get(&child)
                    && !kept.contains_key(&child)
                {
                    kept.insert(
                        child.clone(),
                        ArchivePurgeKept {
                            key: key.clone(),
                            reasons: vec!["child of kept".into()],
                        },
                    );
                    pending.push_back(child);
                }
            }
            if let Some(thread) = members.get(&card) {
                for member in thread {
                    let entry = head.node(member)?;
                    let text = format!("{}\n{}", entry.title.as_deref().unwrap_or(""), entry.body);
                    let mut tokens: BTreeSet<String> = text
                        .split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_' || c == '.'))
                        .flat_map(|token| {
                            [token.to_owned(), token.trim_end_matches('.').to_owned()]
                        })
                        .collect();
                    tokens.extend(
                        text.split(|c: char| !c.is_ascii_hexdigit())
                            .filter(|token| token.len() == 8)
                            .map(str::to_ascii_lowercase),
                    );
                    for token in tokens {
                        if enabled(Rule::Mentioned)
                            && let Some(targets) = key_index.get(&token)
                        {
                            for target in targets {
                                if !kept.contains_key(target) {
                                    kept.insert(
                                        target.clone(),
                                        ArchivePurgeKept {
                                            key: cards[target].clone(),
                                            reasons: vec!["mentioned by a kept card".into()],
                                        },
                                    );
                                    pending.push_back(target.clone());
                                }
                            }
                        }
                    }
                    for edge in head.edges_from(member)? {
                        if enabled(Rule::Linked)
                            && let Some(targets) = owners.get(&edge.to)
                        {
                            for target in targets {
                                if let Some(key) = cards.get(target)
                                    && !kept.contains_key(target)
                                {
                                    kept.insert(
                                        target.clone(),
                                        ArchivePurgeKept {
                                            key: key.clone(),
                                            reasons: vec!["referenced by a kept card".into()],
                                        },
                                    );
                                    pending.push_back(target.clone());
                                }
                            }
                        }
                    }
                }
            }
        }
        let mut doomed = BTreeSet::new();
        for (id, key) in cards {
            if !kept.contains_key(&id) {
                plan.delete_keys.push(key);
                let mut questions = Vec::new();
                if let Some(thread) = members.get(&id) {
                    for member in thread {
                        if head.node(member)?.kind == WorkNodeKind::Question {
                            questions.push(member.clone());
                        }
                    }
                    doomed.extend(thread.iter().cloned());
                }
                // Read at the pin like the rest, so a draft written since
                // refuses the purge instead of being taken unseen.
                for target in crate::draft::drafts_on(&id, questions) {
                    let draft = self.draft_id(&target)?;
                    match head.row_of(&draft) {
                        Ok(row) => plan.draft_rows.push(row.clone()),
                        Err(WorkError::Storage(hylla_storage::StorageError::NodeNotFound {
                            ..
                        })) => {
                            plan.draft_absent.insert(draft);
                        }
                        Err(other) => return Err(other),
                    }
                }
            }
        }
        for edge in &all_edges {
            if doomed.contains(&edge.to)
                && !doomed.contains(&edge.from)
                && !is_duty_edge_to_its_card(edge)
            {
                let rule = if edge.relation_kind.as_deref() == Some(WorkEdgeKind::ChildOf.as_str())
                {
                    "child"
                } else {
                    "linked"
                };
                plan.conflicts.push(format!(
                    "{rule}: selection would leave an incoming edge from an open node"
                ));
            }
        }
        plan.conflicts.sort();
        plan.conflicts.dedup();
        plan.unmatched_keys = policy
            .keys
            .iter()
            .filter(|key| !matched_keys.contains(*key))
            .cloned()
            .collect();
        plan.cards_closed = plan.delete_keys.len();
        plan.rows = doomed
            .iter()
            .map(|id| head.row_of(id).cloned())
            .collect::<Result<Vec<_>, _>>()?;
        // A duty's edge closes with its card; the duty itself stays open.
        plan.edges = all_edges
            .into_iter()
            .filter(|edge| {
                doomed.contains(&edge.from)
                    || (doomed.contains(&edge.to) && is_duty_edge_to_its_card(edge))
            })
            .collect();
        for (id, card) in kept {
            let private = head
                .node(&id)?
                .column
                .is_some_and(|column| policy.private_columns.contains(&column));
            if !private {
                plan.kept.push(card);
            }
        }
        plan.delete_keys.sort();
        use sha2::Digest;
        let mut digest = sha2::Sha256::new();
        for key in &plan.delete_keys {
            digest.update((key.len() as u64).to_be_bytes());
            digest.update(key.as_bytes());
        }
        plan.selection_hash = digest
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        plan.kept.sort_by(|a, b| a.key.cmp(&b.key));
        Ok(plan)
    }
}
