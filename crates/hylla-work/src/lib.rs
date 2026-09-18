//! The WORK graph: runs, cards, comments, questions, answers and outcomes as
//! nodes and edges in their own `work.db`.
//!
//! Same storage port and adapter as the corpus, different FILE: a corpus
//! query cannot return a work node because the corpus connection never sees
//! this file. That is the whole separation; there is no filter to forget.

use std::collections::BTreeMap;

use camino::Utf8Path;
use futures::TryStreamExt;
use hylla_config::{Cascade, ConfigError, DataDirs, resolve_storage_write_contention};
use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, EdgeQuery, ModelError, Node,
    NodeCore, NodeId, NodeIdBuilder, NodeQuery, Scope, Snapshot, SnapshotPredicate, SnapshotWindow,
};
use hylla_storage::traits::{InitializeContentExpected, VeracityAnchor};
use hylla_storage::{CasExpectation, CasIntent, Storage, StorageError};
use hylla_storage_libsql::{LibsqlStorage, WriteContention};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Artifact every work node lives under; the file, not this id, is what keeps
/// work nodes out of the corpus.
const WORK_ARTIFACT_ID: &str = "hylla.work";
const WORK_BRANCH: &str = "main";

/// Kind of a work-graph node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WorkNodeKind {
    /// One execution of a workflow.
    Run,
    /// A unit of work on the board.
    Card,
    /// Free-form remark on a card.
    Comment,
    /// A question raised on a card.
    Question,
    /// The answer to a question.
    Answer,
    /// The recorded result of a card.
    Outcome,
}

impl WorkNodeKind {
    const ALL: [Self; 6] = [
        Self::Run,
        Self::Card,
        Self::Comment,
        Self::Question,
        Self::Answer,
        Self::Outcome,
    ];

    /// Storage `kind` token.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Run => "work.run",
            Self::Card => "work.card",
            Self::Comment => "work.comment",
            Self::Question => "work.question",
            Self::Answer => "work.answer",
            Self::Outcome => "work.outcome",
        }
    }

    /// Id path segment; distinct per kind so equal keys of different kinds
    /// never share an id.
    fn segment(self) -> &'static str {
        &self.as_str()["work.".len()..]
    }

    fn from_token(token: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == token)
    }
}

/// Kind of a work-graph edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WorkEdgeKind {
    /// card -> run.
    StepOf,
    /// comment | question | outcome -> card.
    On,
    /// answer -> question.
    Answers,
    /// any -> any.
    CausedBy,
}

impl WorkEdgeKind {
    const ALL: [Self; 4] = [Self::StepOf, Self::On, Self::Answers, Self::CausedBy];

    /// Storage `relation_kind` token.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::StepOf => "step_of",
            Self::On => "on",
            Self::Answers => "answers",
            Self::CausedBy => "caused_by",
        }
    }

    fn from_token(token: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == token)
    }

    /// Whether `from -[self]-> to` is a legal endpoint pairing.
    fn admits(self, from: WorkNodeKind, to: WorkNodeKind) -> bool {
        use WorkNodeKind as K;
        match self {
            Self::StepOf => from == K::Card && to == K::Run,
            Self::On => matches!(from, K::Comment | K::Question | K::Outcome) && to == K::Card,
            Self::Answers => from == K::Answer && to == K::Question,
            Self::CausedBy => true,
        }
    }
}

/// Who wrote a node. Never blank.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Author(String);

impl Author {
    /// # Errors
    /// [`WorkError::EmptyAuthor`] on a blank name.
    pub fn new(name: impl Into<String>) -> Result<Self, WorkError> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(WorkError::EmptyAuthor);
        }
        Ok(Self(name))
    }

    /// The author name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Input for [`WorkGraph::create`].
#[derive(Debug, Clone)]
pub struct NewWorkNode {
    /// Node kind.
    pub kind: WorkNodeKind,
    /// Caller-stable key; with `kind` it forms the deterministic id.
    pub key: String,
    /// Who wrote it.
    pub author: Author,
    /// Free text.
    pub body: String,
}

/// A work node as read back.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkNode {
    /// Deterministic path id.
    pub id: NodeId,
    /// Uuid of this version of the node.
    pub uuid: Uuid,
    /// Node kind.
    pub kind: WorkNodeKind,
    /// Who wrote it.
    pub author: Author,
    /// Free text.
    pub body: String,
}

/// One stored version of a work node and the window it was current for.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkNodeVersion {
    /// The node as that version reads.
    pub node: WorkNode,
    /// When it was current; `version_end == None` is HEAD.
    pub window: SnapshotWindow,
}

/// A work edge as read back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkEdge {
    /// Source node.
    pub from: NodeId,
    /// Edge kind.
    pub kind: WorkEdgeKind,
    /// Target node.
    pub to: NodeId,
}

/// Work-graph failures.
#[derive(Debug, thiserror::Error)]
pub enum WorkError {
    /// An author name was blank.
    #[error("work node author must not be empty")]
    EmptyAuthor,
    /// A key was blank or contained `/`, which would forge another id's path.
    #[error("work node key {key:?} must be non-empty and contain no '/'")]
    InvalidKey {
        /// The rejected key.
        key: String,
    },
    /// `create` targeted an id that already exists; it never overwrites.
    #[error("work node already exists: {id}")]
    AlreadyExists {
        /// The existing id.
        id: NodeId,
    },
    /// `revise` expected a version that is no longer current: another writer
    /// moved the node first. Nothing was written.
    #[error("work node {id} is no longer at version {expected}; another writer moved it first")]
    Drift {
        /// The contested node.
        id: NodeId,
        /// The version uuid the caller revised from.
        expected: Uuid,
    },
    /// An edge's endpoint kinds are not a legal pairing for its kind.
    #[error("edge {edge:?} does not admit {from:?} -> {to:?}")]
    IllegalEdge {
        /// Edge kind.
        edge: WorkEdgeKind,
        /// Source kind.
        from: WorkNodeKind,
        /// Target kind.
        to: WorkNodeKind,
    },
    /// A stored row is not a well-formed work node or edge.
    #[error("row {id} is not a well-formed work row: {reason}")]
    Corrupt {
        /// Offending row id.
        id: NodeId,
        /// What was wrong.
        reason: String,
    },
    /// The storage write-contention declaration is absent or invalid.
    #[error(transparent)]
    Config(#[from] ConfigError),
    /// Snapshot arithmetic failure.
    #[error(transparent)]
    Model(#[from] ModelError),
    /// Storage failure.
    #[error(transparent)]
    Storage(#[from] StorageError),
}

/// Author and uuid ride in the row's content because the storage row has no
/// columns for them; the body stays in the same text so FTS reaches it.
#[derive(Serialize, Deserialize)]
struct Payload {
    uuid: Uuid,
    author: String,
    body: String,
}

fn encode(id: &NodeId, uuid: Uuid, author: &Author, body: &str) -> Result<String, WorkError> {
    serde_json::to_string(&Payload {
        uuid,
        author: author.as_str().to_owned(),
        body: body.to_owned(),
    })
    .map_err(|e| WorkError::Corrupt {
        id: id.clone(),
        reason: e.to_string(),
    })
}

fn decode(node: &Node) -> Result<WorkNode, WorkError> {
    let corrupt = |reason: String| WorkError::Corrupt {
        id: node.core.id.clone(),
        reason,
    };
    let kind = WorkNodeKind::from_token(&node.core.kind)
        .ok_or_else(|| corrupt(format!("unknown kind {:?}", node.core.kind)))?;
    let content = node
        .core
        .content
        .as_deref()
        .ok_or_else(|| corrupt("no content".to_owned()))?;
    let payload: Payload =
        serde_json::from_str(content).map_err(|e| corrupt(format!("payload: {e}")))?;
    let author = Author::new(payload.author).map_err(|e| corrupt(e.to_string()))?;
    Ok(WorkNode {
        id: node.core.id.clone(),
        uuid: payload.uuid,
        kind,
        author,
        body: payload.body,
    })
}

/// The work graph over one storage handle.
pub struct WorkGraph<S: Storage> {
    storage: S,
    artifact: ArtifactRef,
    scope: Scope,
    /// One storage handle is one connection, and a read issued on it while
    /// another caller's write transaction is open sees that transaction's
    /// half-written rows: a revised node reads as absent between its window
    /// closing and its successor landing. Every operation here holds this, so
    /// callers sharing a handle only ever see committed state. Separate handles
    /// are separate connections and need no such exclusion.
    serial: futures::lock::Mutex<()>,
}

impl WorkGraph<LibsqlStorage> {
    /// Opens `work.db` at the path hylla-config resolves.
    ///
    /// # Errors
    /// As [`open_at`](Self::open_at).
    pub async fn open(dirs: &DataDirs, cascade: &Cascade) -> Result<Self, WorkError> {
        Self::open_at(&dirs.work_db().path, cascade).await
    }

    /// Opens a work db at an explicit path under the write-contention policy
    /// `cascade` declares.
    ///
    /// Separate handles and processes share one `work.db`; without a declared
    /// lock wait a rival's write surfaces as an error instead of a wait, and the
    /// adapter has no bound of its own to choose.
    ///
    /// # Errors
    /// [`WorkError::Config`] naming the key for an undeclared or invalid policy,
    /// resolved before the file is touched; storage open or schema failure.
    pub async fn open_at(path: &Utf8Path, cascade: &Cascade) -> Result<Self, WorkError> {
        let declared = resolve_storage_write_contention(cascade)?;
        let policy = WriteContention::from_millis(
            declared.busy_timeout_ms.value,
            declared.max_attempts.value,
            declared.base_backoff_ms.value,
            declared.max_backoff_ms.value,
        )
        .map_err(StorageError::from)?;
        let storage = LibsqlStorage::open_local(path.as_std_path())
            .await
            .map_err(StorageError::from)?;
        storage
            .configure_write_contention(policy)
            .map_err(StorageError::from)?;
        Self::from_storage(storage).await
    }
}

impl<S: Storage> WorkGraph<S> {
    /// Wraps any storage port and ensures its schema.
    ///
    /// # Errors
    /// Schema failure.
    pub async fn from_storage(storage: S) -> Result<Self, WorkError> {
        storage.ensure_schema().await?;
        let artifact = ArtifactRef::new(WORK_ARTIFACT_ID, WORK_BRANCH)?;
        let scope = Scope::Artifact(artifact.clone());
        Ok(Self {
            storage,
            artifact,
            scope,
            serial: futures::lock::Mutex::new(()),
        })
    }

    /// The underlying storage port. Reads through it bypass this handle's
    /// serialization and may observe a concurrent `create` or `revise` on the
    /// same handle mid-write.
    pub fn storage(&self) -> &S {
        &self.storage
    }

    /// Deterministic id for `(kind, key)`.
    ///
    /// # Errors
    /// [`WorkError::InvalidKey`].
    pub fn id_for(&self, kind: WorkNodeKind, key: &str) -> Result<NodeId, WorkError> {
        if key.trim().is_empty() || key.contains('/') {
            return Err(WorkError::InvalidKey {
                key: key.to_owned(),
            });
        }
        Ok(NodeIdBuilder::new(&self.artifact)
            .segment(kind.segment())
            .segment(key)
            .build())
    }

    /// Creates a node with its outgoing edges in one guarded write.
    ///
    /// Of any number of racing creates of one id, through any handles on one
    /// file, exactly one succeeds, and it lands node and edges together or not
    /// at all.
    ///
    /// # Errors
    /// Invalid key, [`WorkError::AlreadyExists`], illegal edge pairing, or
    /// storage failure.
    pub async fn create(
        &self,
        new: NewWorkNode,
        links: &[(WorkEdgeKind, NodeId)],
    ) -> Result<WorkNode, WorkError> {
        let id = self.id_for(new.kind, &new.key)?;
        let _serial = self.serial.lock().await;
        match self.storage.get_node(&self.scope, &id).await {
            Ok(_) => return Err(WorkError::AlreadyExists { id }),
            Err(StorageError::NodeNotFound { .. }) => {}
            Err(other) => return Err(other.into()),
        }
        for (edge, target) in links {
            let to = self.read_node(target).await?.kind;
            if !edge.admits(new.kind, to) {
                return Err(WorkError::IllegalEdge {
                    edge: *edge,
                    from: new.kind,
                    to,
                });
            }
        }

        let head = self.storage.graph_head(Some(self.scope.clone())).await?;
        let band = head.max_snapshot / Snapshot::SCALE + 1;
        let window = SnapshotWindow::open(Snapshot::committed(band)?);

        let uuid = Uuid::new_v4();
        let content = encode(&id, uuid, &new.author, &new.body)?;
        let node = Node {
            core: NodeCore {
                id: id.clone(),
                scope: self.scope.clone(),
                kind: new.kind.as_str().into(),
                name: new.key.clone().into(),
                locator: None,
                content: Some(content),
                veracity: None,
                embedding_rejected: false,
            },
            version: window,
            enrichment: None,
        };
        let edges = links
            .iter()
            .map(|(kind, to)| Edge {
                from: id.clone(),
                to: to.clone(),
                edge_family: EdgeFamily::DependsOn,
                relation_kind: Some(kind.as_str().into()),
                scope: self.scope.clone(),
                algo_provenance: "human-curated".into(),
                confidence: 1.0,
                confidence_tier: ConfidenceTier::Extracted,
                veracity: None,
                version: window,
            })
            .collect();
        // Existence is decided by the storage gate inside the write transaction,
        // not by the read above: that read only spares a doomed write, and two
        // handles (or processes) on one work.db both pass it. Node and links ride
        // the same guarded write so a created node never stands without them.
        let claimed = self
            .storage
            .apply_cas(
                ChangeSet {
                    scope: self.scope.clone(),
                    evict_file_paths: Vec::new(),
                    nodes: vec![node],
                    edges,
                },
                CasExpectation {
                    node_id: id.clone(),
                    expected_version_start: window.version_start,
                    intent: CasIntent::InitializeContent {
                        expected: InitializeContentExpected::Missing,
                    },
                },
            )
            .await;
        match claimed {
            Ok(_) => {}
            // Only a row the gate found makes this AlreadyExists; any other drift
            // is a malformed batch and surfaces as itself.
            Err(StorageError::CasDrift { id: drifted, .. })
                if drifted == id && self.storage.get_node(&self.scope, &id).await.is_ok() =>
            {
                return Err(WorkError::AlreadyExists { id });
            }
            Err(other) => return Err(other.into()),
        }

        Ok(WorkNode {
            id,
            uuid,
            kind: new.kind,
            author: new.author,
            body: new.body,
        })
    }

    /// Reads one node at HEAD.
    ///
    /// # Errors
    /// Missing node, malformed row, or storage failure.
    pub async fn node(&self, id: &NodeId) -> Result<WorkNode, WorkError> {
        let _serial = self.serial.lock().await;
        self.read_node(id).await
    }

    async fn read_node(&self, id: &NodeId) -> Result<WorkNode, WorkError> {
        decode(&self.storage.get_node(&self.scope, id).await?)
    }

    /// Replaces `expected`'s author and body as ONE versioned write: the
    /// current window closes and a new one opens in the same transaction, so
    /// every prior version stays readable through [`history`](Self::history).
    ///
    /// Guarded by compare-and-swap on `expected`'s version: of any number of
    /// racing revisions from one version, through any handles on one file,
    /// exactly one lands; the rest get [`WorkError::Drift`] and write nothing.
    ///
    /// # Errors
    /// [`WorkError::Drift`], a missing node, a malformed row, or storage failure.
    pub async fn revise(
        &self,
        expected: &WorkNode,
        author: Author,
        body: impl Into<String>,
    ) -> Result<WorkNode, WorkError> {
        let id = &expected.id;
        let drift = || WorkError::Drift {
            id: id.clone(),
            expected: expected.uuid,
        };
        let _serial = self.serial.lock().await;
        let current = self.storage.get_node(&self.scope, id).await?;
        let read = decode(&current)?;
        if read.uuid != expected.uuid {
            return Err(drift());
        }

        let head = self.storage.graph_head(Some(self.scope.clone())).await?;
        let band = head.max_snapshot / Snapshot::SCALE + 1;
        let body = body.into();
        let uuid = Uuid::new_v4();
        let mut next = current.clone();
        next.version = SnapshotWindow::open(Snapshot::committed(band)?);
        next.core.content = Some(encode(id, uuid, &author, &body)?);

        // The one guarded intent whose gate is version_start AND content
        // fingerprint with a mandatory advance: a work row has no locator for a
        // region anchor, and each version's content carries its own uuid, so the
        // fingerprint pins the exact version the caller read.
        let anchor = VeracityAnchor {
            expected_version_start: current.version.version_start,
            expected_content_hash: current.core.content_fingerprint(),
        };
        let landed = self
            .storage
            .apply_cas(
                ChangeSet {
                    scope: self.scope.clone(),
                    evict_file_paths: Vec::new(),
                    nodes: vec![next],
                    edges: Vec::new(),
                },
                CasExpectation {
                    node_id: id.clone(),
                    expected_version_start: current.version.version_start,
                    intent: CasIntent::VeracityWrite {
                        anchors: BTreeMap::from([(id.clone(), anchor)]),
                    },
                },
            )
            .await;
        match landed {
            Ok(_) => {}
            Err(StorageError::CasDrift { id: drifted, .. }) if drifted == *id => {
                return Err(drift());
            }
            Err(other) => return Err(other.into()),
        }

        Ok(WorkNode {
            id: id.clone(),
            uuid,
            kind: read.kind,
            author,
            body,
        })
    }

    /// Every node of `kind` at HEAD, cursor-drained.
    ///
    /// # Errors
    /// Malformed row or storage failure.
    pub async fn nodes_of(&self, kind: WorkNodeKind) -> Result<Vec<WorkNode>, WorkError> {
        let _serial = self.serial.lock().await;
        let rows: Vec<Node> = self
            .storage
            .nodes(NodeQuery {
                scope: Some(self.scope.clone()),
                kinds: vec![kind.as_str().into()],
                ..NodeQuery::default()
            })
            .try_collect()
            .await?;
        rows.iter().map(decode).collect()
    }

    /// Every stored version of `id`, oldest first.
    ///
    /// # Errors
    /// Missing node, malformed row, or storage failure.
    pub async fn history(&self, id: &NodeId) -> Result<Vec<WorkNodeVersion>, WorkError> {
        let _serial = self.serial.lock().await;
        let kind = self.read_node(id).await?.kind;
        let rows: Vec<Node> = self
            .storage
            .nodes(NodeQuery {
                scope: Some(self.scope.clone()),
                kinds: vec![kind.as_str().into()],
                snapshot: Some(SnapshotPredicate::AtOrAfter(Snapshot::committed(0)?)),
                ..NodeQuery::default()
            })
            .try_filter(|node| std::future::ready(&node.core.id == id))
            .try_collect()
            .await?;
        let mut history = rows
            .iter()
            .map(|row| {
                Ok(WorkNodeVersion {
                    node: decode(row)?,
                    window: row.version,
                })
            })
            .collect::<Result<Vec<_>, WorkError>>()?;
        history.sort_by_key(|v| v.window.version_start);
        Ok(history)
    }

    /// Reads a node's outgoing edges at HEAD.
    ///
    /// # Errors
    /// Malformed edge row or storage failure.
    pub async fn edges_from(&self, id: &NodeId) -> Result<Vec<WorkEdge>, WorkError> {
        let _serial = self.serial.lock().await;
        let rows: Vec<Edge> = self
            .storage
            .edges(EdgeQuery {
                scope: Some(self.scope.clone()),
                from: Some(id.clone()),
                ..EdgeQuery::default()
            })
            .try_collect()
            .await?;
        rows.into_iter()
            .map(|e| {
                let kind = e
                    .relation_kind
                    .as_deref()
                    .and_then(WorkEdgeKind::from_token)
                    .ok_or_else(|| WorkError::Corrupt {
                        id: e.from.clone(),
                        reason: format!("unknown edge kind {:?}", e.relation_kind),
                    })?;
                Ok(WorkEdge {
                    from: e.from,
                    kind,
                    to: e.to,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_author_is_refused() {
        assert!(matches!(Author::new("  "), Err(WorkError::EmptyAuthor)));
    }

    #[test]
    fn edge_pairings_follow_the_schema() {
        use WorkNodeKind as K;
        assert!(WorkEdgeKind::StepOf.admits(K::Card, K::Run));
        assert!(!WorkEdgeKind::StepOf.admits(K::Comment, K::Run));
        assert!(WorkEdgeKind::On.admits(K::Question, K::Card));
        assert!(!WorkEdgeKind::On.admits(K::Answer, K::Card));
        assert!(WorkEdgeKind::Answers.admits(K::Answer, K::Question));
        assert!(!WorkEdgeKind::Answers.admits(K::Answer, K::Card));
    }

    #[test]
    fn tokens_round_trip() {
        for k in WorkNodeKind::ALL {
            assert_eq!(WorkNodeKind::from_token(k.as_str()), Some(k));
        }
        for k in WorkEdgeKind::ALL {
            assert_eq!(WorkEdgeKind::from_token(k.as_str()), Some(k));
        }
    }
}
