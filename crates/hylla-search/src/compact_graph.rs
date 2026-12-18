//! Published graph columns for the desktop drawing. A reader owns one immutable
//! answer. A replaced token fails explicitly rather than splicing two snapshots.

mod columns;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use std::time::Duration;

use futures::TryStreamExt;
use hylla_model::{
    ArtifactRef, EdgeFamily, EdgeQuery, NodeQuery, Scope, Snapshot, SnapshotPredicate,
};
use hylla_storage::{GraphHead, Storage, StorageError};
use serde::Serialize;
use tokio::sync::Mutex;

use crate::analytics::{ConceptGroup, GraphExclusions, graph_stats};

/// The graph connection accepts only an explicitly published commit. Open
/// rows may already belong to the next candidate.
///
/// # Errors
/// Propagates the artifact lookup error, including a missing artifact.
pub async fn published_snapshot(
    storage: &dyn Storage,
    artifact: &ArtifactRef,
) -> Result<Option<Snapshot>, StorageError> {
    let at = storage.get_artifact(artifact).await?.latest_version;
    Ok((at.value() > 0 && at.is_committed()).then_some(at))
}

#[derive(Clone, PartialEq, Eq)]
struct Request {
    artifact: ArtifactRef,
    at: Snapshot,
    kinds: Vec<String>,
    packages: bool,
    groups: bool,
}

#[derive(Clone, Serialize)]
struct Header {
    version: u32,
    token: String,
    snapshot: i64,
    preparation_ms: f64,
    node_total: u64,
    edge_total: u64,
    link_count: usize,
    byte_length: usize,
    kind_names: Vec<String>,
    edge_types: Vec<(EdgeFamily, Option<String>)>,
    excluded: GraphExclusions,
    concept_groups: Vec<ConceptGroup>,
}

struct Answer {
    request: Request,
    header: Arc<Header>,
    bytes: Vec<u8>,
}

impl Header {
    fn marker(&self) -> GraphHead {
        GraphHead {
            node_count: self.node_total + self.excluded.nodes,
            edge_count: self.edge_total + self.excluded.edges_left_out,
            max_snapshot: self.snapshot,
        }
    }
}

/// One per store, shared by background preparation and all desktop windows.
#[derive(Clone)]
pub struct CompactGraph(Arc<Reader>);

struct Reader {
    storage: Arc<dyn Storage>,
    answer: Mutex<Option<Answer>>,
    markers: Mutex<HashMap<ArtifactRef, GraphHead>>,
}

impl CompactGraph {
    /// Bind the cache to the lifetime and identity of this store.
    pub fn new(storage: Arc<dyn Storage>) -> Self {
        Self(Arc::new(Reader {
            storage,
            answer: Mutex::new(None),
            markers: Mutex::new(HashMap::new()),
        }))
    }

    async fn pin(&self, artifact: &ArtifactRef) -> Result<Snapshot, String> {
        published_snapshot(self.0.storage.as_ref(), artifact)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "This graph has no published committed snapshot.".to_owned())
    }

    /// Counts for the largest-artifact picker. A steady poll reads only metadata.
    ///
    /// # Errors
    /// Returns the storage error if publication or its counts cannot be read.
    pub async fn published(&self, artifact: &ArtifactRef) -> Result<GraphHead, String> {
        let db = self.0.storage.as_ref();
        let Some(at) = published_snapshot(db, artifact)
            .await
            .map_err(|e| e.to_string())?
        else {
            return Ok(GraphHead::default());
        };
        let mut markers = self.0.markers.lock().await;
        if let Some(head) = markers
            .get(artifact)
            .filter(|h| h.max_snapshot == at.value())
        {
            return Ok(*head);
        }
        let stats = graph_stats(
            db,
            Some(Scope::Artifact(artifact.clone())),
            SnapshotPredicate::At(at),
        )
        .await
        .map_err(|e| e.to_string())?;
        let head = GraphHead {
            node_count: stats.node_count,
            edge_count: stats.edge_count,
            max_snapshot: at.value(),
        };
        markers.insert(artifact.clone(), head);
        Ok(head)
    }

    /// Prepare the default drawing after startup. Background work yields to
    /// foreground readers and follows their chosen artifact after a switch.
    pub fn warm(&self) {
        let weak = Arc::downgrade(&self.0);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(2)).await;
                let Some(reader) = weak.upgrade() else { break };
                let graph = Self(reader);
                if graph.prepare().await.is_err() {
                    // A failed preparation is never served. A foreground open
                    // reports the actual error; avoid hammering a failing store.
                    drop(graph);
                    tokio::time::sleep(Duration::from_secs(30)).await;
                }
            }
        });
    }

    async fn prepare(&self) -> Result<(), String> {
        let previous = {
            let Ok(slot) = self.0.answer.try_lock() else {
                return Ok(());
            };
            slot.as_ref().map(|a| a.request.clone())
        };
        let mut request = if let Some(existing) = previous.as_ref() {
            let at = self.pin(&existing.artifact).await?;
            if existing.at == at {
                return Ok(());
            }
            Request {
                at,
                ..existing.clone()
            }
        } else {
            let artifacts = self
                .0
                .storage
                .list_artifacts()
                .await
                .map_err(|e| e.to_string())?;
            let mut best = None;
            let mut count = 0;
            for (artifact, meta) in &artifacts {
                if meta.latest_version.value() <= 0 || !meta.latest_version.is_committed() {
                    continue;
                }
                let n = if artifacts.len() == 1 {
                    0
                } else {
                    self.published(artifact).await?.node_count
                };
                if best.is_none() || n > count {
                    best = Some(artifact.clone());
                    count = n;
                }
            }
            let Some(artifact) = best else { return Ok(()) };
            Request {
                at: self.pin(&artifact).await?,
                artifact,
                kinds: vec![],
                packages: false,
                groups: true,
            }
        };
        let Ok(mut slot) = self.0.answer.try_lock() else {
            return Ok(());
        };
        if slot.as_ref().map(|a| &a.request) != previous.as_ref() {
            return Ok(());
        }
        request.at = self.pin(&request.artifact).await?;
        self.build(&mut slot, request).await?;
        Ok(())
    }

    /// UTF-8 metadata for the versioned numeric columns returned by [`Self::part`].
    ///
    /// # Errors
    /// Fails on an absent publication, storage error or unrepresentable graph.
    pub async fn header(
        &self,
        artifact: &ArtifactRef,
        kinds: &[String],
        packages: bool,
        groups: bool,
    ) -> Result<Vec<u8>, String> {
        let header = self.open(artifact, kinds, packages, groups).await?;
        serde_json::to_vec(header.as_ref()).map_err(|e| e.to_string())
    }

    async fn open(
        &self,
        artifact: &ArtifactRef,
        kinds: &[String],
        packages: bool,
        groups: bool,
    ) -> Result<Arc<Header>, String> {
        let mut slot = self.0.answer.lock().await;
        let request = Request {
            artifact: artifact.clone(),
            at: self.pin(artifact).await?,
            kinds: kinds.to_vec(),
            packages,
            groups,
        };
        self.build(&mut slot, request).await
    }

    async fn build(
        &self,
        slot: &mut Option<Answer>,
        request: Request,
    ) -> Result<Arc<Header>, String> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let db = self.0.storage.as_ref();
        if let Some(answer) = slot.as_mut().filter(|a| a.request == request) {
            // Corpus concepts can change independently of the artifact. Keep
            // the drawing bytes but invalidate the client's cached metadata.
            if request.groups {
                let current = groups(db, &request).await.map_err(|e| e.to_string())?;
                if current != answer.header.concept_groups {
                    let header = Arc::make_mut(&mut answer.header);
                    header.concept_groups = current;
                    header.token = NEXT.fetch_add(1, Ordering::Relaxed).to_string();
                }
            }
            return Ok(answer.header.clone());
        }
        let started = std::time::Instant::now();
        let visitor = Arc::new(columns::Drawing::new(&request));
        db.visit_graph(&request.artifact, request.at, visitor.clone())
            .await
            .map_err(|e| e.to_string())?;
        let drawing = Arc::try_unwrap(visitor).map_err(|_| "Graph reader retained its visitor")?;
        let token = NEXT.fetch_add(1, Ordering::Relaxed).to_string();
        let (mut header, bytes) = tokio::task::spawn_blocking(move || drawing.finish(token))
            .await
            .map_err(|e| e.to_string())??;
        if request.groups {
            header.concept_groups = groups(db, &request).await.map_err(|e| e.to_string())?;
        }
        header.preparation_ms = started.elapsed().as_secs_f64() * 1000.0;
        self.0
            .markers
            .lock()
            .await
            .insert(request.artifact.clone(), header.marker());
        let header = Arc::new(header);
        *slot = Some(Answer {
            request,
            header: header.clone(),
            bytes,
        });
        Ok(header)
    }

    /// One bounded slice of the answer identified by the header.
    ///
    /// # Errors
    /// A replaced token or an offset outside the payload is an explicit error.
    pub async fn part(&self, token: &str, offset: usize) -> Result<Vec<u8>, String> {
        let slot = self.0.answer.lock().await;
        let answer = slot
            .as_ref()
            .filter(|a| a.header.token == token)
            .ok_or("Graph replaced. Reload to read the new snapshot.")?;
        let rest = answer
            .bytes
            .get(offset..)
            .filter(|b| !b.is_empty())
            .ok_or("Graph part is outside the answer.")?;
        Ok(rest[..rest.len().min(4 * 1024 * 1024)].to_vec())
    }
}

// Concept metadata is global. Membership belongs to each artifact's own
// publication; an empty catalogue needs no scan of member identities.
async fn groups(db: &dyn Storage, request: &Request) -> Result<Vec<ConceptGroup>, StorageError> {
    let mut nodes = db.nodes(NodeQuery {
        scope: Some(Scope::Corpus),
        kinds: vec!["concept.Concept".into()],
        ..Default::default()
    });
    let mut result = Vec::new();
    while let Some(node) = nodes.try_next().await? {
        let summary = node
            .core
            .content
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_default();
        result.push(ConceptGroup {
            concept_id: node.core.id,
            slug: node.core.name.to_string(),
            summary_missing: summary.is_empty(),
            summary,
            members: vec![],
        });
    }
    if result.is_empty() {
        return Ok(result);
    }
    for (artifact, meta) in db.list_artifacts().await? {
        let at = if artifact == request.artifact {
            request.at
        } else {
            meta.latest_version
        };
        if at.value() <= 0 || !at.is_committed() {
            continue;
        }
        let scope = Scope::Artifact(artifact);
        let snapshot = Some(SnapshotPredicate::At(at));
        for group in &mut result {
            let edges = db.graph_edges(EdgeQuery {
                scope: Some(scope.clone()),
                snapshot,
                to: Some(group.concept_id.clone()),
                kinds: vec![crate::analytics::concept_group::EXPRESSES_EDGE_KIND.into()],
                ..Default::default()
            });
            let ids: Vec<_> = edges.map_ok(|edge| edge.from).try_collect().await?;
            if ids.is_empty() {
                continue;
            }
            let mut rows = db.node_labels_by_ids(&scope, &ids, snapshot);
            while let Some(row) = rows.try_next().await? {
                group.members.push(row.id);
            }
        }
    }
    Ok(result)
}
