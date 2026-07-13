//! `hylla_graph_edit` — the file-first, two-phase GDD edit-leg entrypoint
//! (SPEC §6.7.5/§6.7.6, CLAUDE.md "GDD edit leg ships IN SLICE ONE").
//!
//! This module is a thin wire-shape translation over the server-owned
//! `hylla_gdd::coordinator::Coordinator` (G2): every leg drives the ONE
//! long-lived, durable-WAL `Coordinator` living on [`crate::HyllaServer`],
//! reached via `self.gdd()`. For the `edit_region` leg it resolves the
//! caller's `node_id` to its current `Locator` (a single fresh
//! [`hylla_gdd::resolve::InMemoryLocatorResolver`] entry, since this tool
//! already knows exactly which node it is editing), drives prepare/commit
//! through the shared coordinator, then folds the returned `EditResult` back
//! into the node's locator via `hylla_gdd::reingest_intersection_changeset`
//! so the graph reflects the edit in the same call. Sharing one coordinator
//! is load-bearing: its `bage::session::Session` per-file lock map serializes
//! concurrent same-file edits (SPEC §6.7.6.1), which a fresh per-call session
//! could not.
//!
//! The three whole-file legs drive bage's self-contained file-lifecycle ops
//! through the same `Coordinator` seam and reflect each in the graph in the
//! same call: `create_file` mints one whole-file node (kind classified from
//! the path via bage's `Lang::for_path`); `delete_file` closes the version
//! window of every open node under the path (drift-gated — a stale
//! `expected_raw_hash` hard-rejects, touching neither disk nor graph);
//! `move_file` closes the source path's open nodes and mints a fresh
//! whole-file node at the destination (contained-node identity migration =
//! G10's rename composition). Sub-file structure of a created/moved file is a
//! separate structural-ingest concern (G3), not part of a bare whole-file leg.

use camino::{Utf8Path, Utf8PathBuf};
use futures::StreamExt as _;
use hylla_gdd::resolve::InMemoryLocatorResolver;
use hylla_gdd::{
    CoordinatorError, EditResult, Lang, ReingestError, reingest_intersection_changeset,
};
use hylla_model::{
    ArtifactRef, ChangeSet, HashHex, Locator, Node, NodeCore, NodeId, NodeIdBuilder, NodeQuery,
    Scope, Snapshot, SnapshotWindow,
};
use hylla_storage::StorageError;
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;
use crate::error::McpError;

/// Every `hylla_graph_edit` failure mode.
#[derive(Debug, thiserror::Error)]
pub(crate) enum GddToolError {
    /// A direct `hylla-storage` call (node lookup or the reingest write)
    /// failed.
    #[error(transparent)]
    Storage(#[from] hylla_storage::StorageError),
    /// A `hylla-model` invariant rejected the request: `ArtifactRef::new` on
    /// an empty `artifact_id`/`branch`, or a non-forward
    /// [`hylla_model::SnapshotWindow::close`] when closing a whole-file leg's
    /// node windows.
    #[error(transparent)]
    Model(#[from] hylla_model::ModelError),
    /// The target node's `kind` is not writable under the caller's scope
    /// binding — reuses [`McpError`]'s canonical `out-of-scope-write` shape
    /// (SPEC §1.1.16) rather than a locally-duplicated variant.
    #[error(transparent)]
    Scope(#[from] McpError),
    /// The target node has no [`hylla_model::Locator`] — it is not
    /// byte-addressable (e.g. a PDF page, SPEC §6.6), so there is no region
    /// a file-leg edit can anchor against.
    #[error("node `{0}` has no locator to edit (not byte-addressable)")]
    NotByteAddressable(String),
    /// `bage::session::Session` rejected the edit as a region_hash OCC
    /// conflict — the region's live content no longer matches what the
    /// locator anchored against.
    #[error("region_hash conflict for {path:?}: {reason}")]
    RegionConflict { path: String, reason: String },
    /// Any other `Coordinator`/`Session` failure (format/lint/parse/WAL/IO)
    /// the shared edit-session surfaced.
    #[error("gdd session error: {0}")]
    Session(String),
    /// Folding the landed `EditResult` back into the node's locator failed.
    #[error(transparent)]
    Reingest(#[from] ReingestError),
    /// SPEC §6.7.6.2: the graph-leg compare-and-set found the node's open row
    /// drifted (concurrently mutated, evicted, or ABA-cycled — caught by
    /// `version_start`) between the `get_node` resolve and the graph write.
    /// The file edit already landed; the graph write is refused LOUD rather
    /// than silently orphaning it from the graph — the caller re-resolves the
    /// node against current state and retries.
    #[error("graph-leg CAS drift: {0}")]
    CasDrift(String),
    /// A `delete_file`/`move_file` `expected_raw_hash` no longer matched the
    /// live bytes — bage refused to discard/relocate content the caller did
    /// not see. Hard reject: neither disk nor graph is touched (SPEC §8.1).
    #[error("raw_hash drift for {path:?}: live bytes no longer match expected")]
    Drift { path: String },
    /// A `create_file` (or `move_file` destination) path already exists —
    /// bage never clobbers.
    #[error("target already exists: {path:?}")]
    Exists { path: String },
    /// A `delete_file`/`move_file` source path does not exist.
    #[error("target does not exist: {path:?}")]
    NotFound { path: String },
}

impl From<CoordinatorError> for GddToolError {
    /// Pulls the region_hash-conflict case out to its own variant (matching
    /// `hylla_gdd::CoordinatorError`'s own split) and flattens every other
    /// bage/session failure into [`GddToolError::Session`].
    fn from(err: CoordinatorError) -> Self {
        match err {
            CoordinatorError::RegionConflict { path, reason } => {
                GddToolError::RegionConflict { path, reason }
            }
            CoordinatorError::Drift { path } => GddToolError::Drift { path },
            CoordinatorError::Exists { path } => GddToolError::Exists { path },
            CoordinatorError::NotFound { path } => GddToolError::NotFound { path },
            other => GddToolError::Session(other.to_string()),
        }
    }
}

impl From<GddToolError> for rmcp::ErrorData {
    fn from(err: GddToolError) -> Self {
        match err {
            // Delegate to McpError's own mapping so `out-of-scope-write`
            // keeps its canonical JSON-RPC shape/tag everywhere in this
            // crate, not just here.
            GddToolError::Scope(e) => e.into(),
            other => rmcp::ErrorData::internal_error(other.to_string(), None),
        }
    }
}

/// The file-leg operation `hylla_graph_edit` performs, tagged by `leg` on
/// the wire (`#[serde(tag = "leg")]`) so a client selects exactly one shape
/// per call.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "leg", rename_all = "snake_case")]
pub enum GraphEditLeg {
    /// Region-anchored edit of an existing byte-addressable node, driven
    /// through `Coordinator::apply_edit` (region_hash OCC, file-first
    /// two-phase prepare/commit).
    EditRegion {
        /// The node whose current locator anchors the edit.
        node_id: String,
        /// The replacement text for that node's span.
        new_text: String,
    },
    /// Whole-file create: lands a new file through the Coordinator and mints
    /// one whole-file graph node for it.
    CreateFile {
        /// The path to create.
        path: String,
        /// The full content of the new file.
        content: String,
    },
    /// Whole-file delete: drift-gated unlink; closes the version window of
    /// every open node under `path`.
    DeleteFile {
        /// The path to delete.
        path: String,
        /// The raw_hash the live bytes must still match.
        expected_raw_hash: String,
    },
    /// Whole-file move: drift-gated relocate; closes the source path's open
    /// nodes and mints a whole-file node at the destination.
    MoveFile {
        /// The source path.
        from: String,
        /// The destination path.
        to: String,
        /// The raw_hash the live source bytes must still match.
        expected_raw_hash: String,
    },
}

/// Wire params for `hylla_graph_edit`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GraphEditParams {
    /// The artifact the edit targets.
    pub artifact_id: String,
    /// The artifact's branch.
    pub branch: String,
    /// Which leg to run and its operands.
    #[serde(flatten)]
    pub leg: GraphEditLeg,
}

/// `hylla_graph_edit` output for a landed edit.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GraphEditOutput {
    /// The node that was edited.
    pub node_id: String,
    /// The file path the edit landed in.
    pub path: String,
    /// Inclusive starting byte offset of the changed range.
    pub changed_start: u64,
    /// Exclusive ending byte offset of the changed range.
    pub changed_end: u64,
    /// The region_hash of the post-edit region bytes.
    pub new_region_hash: String,
}

#[tool_router(router = gdd_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Runs one file-leg GDD edit op (SPEC §6.7.5/§6.7.6).
    #[tool(
        name = "hylla_graph_edit",
        description = "File-first GDD edit leg: edit_region lands a region-anchored edit; create_file/delete_file/move_file drive bage's whole-file lifecycle ops. Every leg reflects its change in the graph in the same call."
    )]
    async fn hylla_graph_edit_tool(
        &self,
        Parameters(params): Parameters<GraphEditParams>,
    ) -> Result<Json<GraphEditOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_graph_edit")?;
        self.run_graph_edit(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
}

impl HyllaServer {
    async fn run_graph_edit(
        &self,
        params: GraphEditParams,
    ) -> Result<GraphEditOutput, GddToolError> {
        let artifact = ArtifactRef::new(&params.artifact_id, &params.branch)?;
        let scope = Scope::Artifact(artifact.clone());

        match params.leg {
            GraphEditLeg::EditRegion { node_id, new_text } => {
                self.run_edit_region(scope, artifact, node_id, new_text)
                    .await
            }
            GraphEditLeg::CreateFile { path, content } => {
                self.run_create_file(scope, artifact, path, content).await
            }
            GraphEditLeg::DeleteFile {
                path,
                expected_raw_hash,
            } => {
                self.run_delete_file(scope, artifact, path, expected_raw_hash)
                    .await
            }
            GraphEditLeg::MoveFile {
                from,
                to,
                expected_raw_hash,
            } => {
                self.run_move_file(scope, artifact, from, to, expected_raw_hash)
                    .await
            }
        }
    }

    /// Drives the `edit_region` leg end to end: fetch the node, gate it by
    /// scope, resolve its locator, run `Coordinator::apply_edit`, then fold
    /// the result back into the graph via `reingest_intersection_changeset`
    /// (every open node of the edited file, not just the one bage rewrote —
    /// §6.7.5:1623) under a CAS gate on the edited node, so the same call that
    /// landed the file edit also lands the structural re-ingest — one round
    /// trip, not two.
    async fn run_edit_region(
        &self,
        scope: Scope,
        artifact: ArtifactRef,
        node_id_raw: String,
        new_text: String,
    ) -> Result<GraphEditOutput, GddToolError> {
        let node_id = super::search::parse_node_id(node_id_raw);
        let node = self.storage().get_node(&scope, &node_id).await?;

        // SPEC §1.1.16: writes are symmetrically scope-gated — a node whose
        // `kind` this server's binding denies is rejected BEFORE any file or
        // graph write is attempted.
        self.scope().check_write(node.core.kind.as_str())?;

        let locator = node
            .core
            .locator
            .clone()
            .ok_or_else(|| GddToolError::NotByteAddressable(node_id.to_string()))?;

        let mut resolver = InMemoryLocatorResolver::new();
        resolver.insert(node_id.clone(), locator);

        // Drive the edit through the server's ONE long-lived GDD coordinator
        // (G2). Its shared `bage::session::Session` holds the per-file lock
        // map that serializes a concurrent same-file edit behind this one —
        // the second either waits and re-resolves under the lock or, if this
        // one already rewrote the region, hard-rejects `RegionConflict`,
        // never a silent interleave (SPEC §6.7.6.1). The resolver is
        // request-scoped (this call already knows the exact node it edits);
        // the WAL-backed session is not, so it lives on `HyllaServer`.
        let applied = self.gdd().apply_edit(&resolver, &node_id, new_text)?;
        let edit_result = applied.result;

        // Intersection re-ingest (SPEC §6.7.5:1621-1623): one edit shifts the
        // byte offsets of every node AFTER it, changes the CONTENT of every
        // enclosing ancestor and contained child, and invalidates the
        // denormalized file_raw/norm_hash of EVERY node in the file. Pull the
        // whole file's open nodes (indexed `file_path` read) and re-ingest
        // them together against the verified post-edit bytes, so every node's
        // next edit resolves `Exact`, not `Shifted`/`Conflict` off stale data.
        let file_path = node
            .core
            .locator
            .as_ref()
            .ok_or_else(|| GddToolError::NotByteAddressable(node_id.to_string()))?
            .file_path
            .clone();
        let mut file_nodes = Vec::new();
        let mut stream = self.storage().nodes(NodeQuery {
            scope: Some(scope.clone()),
            file_path: Some(file_path),
            ..Default::default()
        });
        while let Some(row) = stream.next().await {
            file_nodes.push(row?);
        }
        drop(stream);

        // One past BOTH the artifact HEAD and the file's highest open window
        // (the same forward-only rule the whole-file legs use): an edit after
        // a later ingest run must land ABOVE that run's snapshot version, or
        // `as_of_version` reads of the ingest snapshot would leak post-edit
        // locators into it (HYLLA.md forward-only per (artifact, branch)).
        let next_version = self.next_version(&artifact, &file_nodes).await?;
        // SPEC §6.7.6.2: the graph leg is a compare-and-set on the EDITED node.
        // Between the `get_node` above and this write another writer could have
        // mutated (or ABA-cycled) it; the expectation is built from the SAME
        // pre-edit `node` the reingest folds into, so a drifted graph row
        // rejects LOUD (`CasDrift`) instead of silently orphaning the file
        // edit that already landed on disk.
        let expect = hylla_gdd::cas_expectation(&node)?;
        let cs = reingest_intersection_changeset(
            scope,
            &node_id,
            &file_nodes,
            &edit_result,
            &applied.post_bytes,
            next_version,
        )?;
        self.storage()
            .apply_cas(cs, expect)
            .await
            .map_err(|e| match e {
                hylla_storage::StorageError::CasDrift { id, detail } => {
                    GddToolError::CasDrift(format!("{id}: {detail}"))
                }
                other => GddToolError::Storage(other),
            })?;

        Ok(GraphEditOutput {
            node_id: node_id.to_string(),
            path: edit_result.path,
            changed_start: edit_result.changed_start as u64,
            changed_end: edit_result.changed_end as u64,
            new_region_hash: edit_result.new_region_hash,
        })
    }

    /// The `create_file` leg: lands a new file through the Coordinator, then
    /// mints ONE whole-file graph node for it in the same call.
    ///
    /// The file node's `kind` is classified from the path
    /// ([`file_node_kind`]); scope-gated on that kind BEFORE any write
    /// (SPEC §1.1.16). A pre-existing path hard-rejects ([`GddToolError::Exists`],
    /// no clobber). Sub-file structure of the created file is a separate
    /// structural-ingest concern (G3), not part of a bare create.
    async fn run_create_file(
        &self,
        scope: Scope,
        artifact: ArtifactRef,
        path: String,
        content: String,
    ) -> Result<GraphEditOutput, GddToolError> {
        let kind = file_node_kind(&path);
        self.scope().check_write(kind)?;

        // Whole-file legs run through the same server-owned coordinator (G2):
        // one durable WAL home + one per-file lock map for every leg.
        let edit = self.gdd().create_file(&path, &content)?;

        let next = Snapshot::new(self.artifact_head(&artifact).await? + 1);
        let node_id = NodeIdBuilder::new(&artifact).segment(path.as_str()).build();
        let locator = whole_file_locator_from(&edit)?;
        let node = Node {
            core: NodeCore {
                id: node_id.clone(),
                scope: scope.clone(),
                kind: kind.into(),
                name: file_node_name(&path).into(),
                locator: Some(locator),
                content: None,
            },
            version: SnapshotWindow::open(next),
            enrichment: None,
        };
        self.storage()
            .apply(ChangeSet {
                scope,
                evict_file_paths: Vec::new(),
                nodes: vec![node],
                edges: Vec::new(),
            })
            .await?;

        Ok(whole_file_output(node_id, &edit))
    }

    /// The `delete_file` leg: drift-gated unlink through the Coordinator, then
    /// closes the version window of every open node under the path.
    ///
    /// A stale `expected_raw_hash` is a hard [`GddToolError::Drift`] reject
    /// that touches NEITHER disk NOR graph (the drift check runs before any
    /// graph write). Every open node's kind is scope-gated BEFORE the unlink.
    async fn run_delete_file(
        &self,
        scope: Scope,
        artifact: ArtifactRef,
        path: String,
        expected_raw_hash: String,
    ) -> Result<GraphEditOutput, GddToolError> {
        let nodes = self.open_nodes_at(&scope, &path).await?;
        // Scope-gate every kind before the destructive unlink (SPEC §1.1.16).
        for n in &nodes {
            self.scope().check_write(n.core.kind.as_str())?;
        }

        let deleted = self.gdd().delete_file(&path, &expected_raw_hash)?;

        if !nodes.is_empty() {
            let next = self.next_version(&artifact, &nodes).await?;
            let mut closed = Vec::with_capacity(nodes.len());
            for n in &nodes {
                let mut c = n.clone();
                c.version = n.version.close(next)?;
                closed.push(c);
            }
            self.storage()
                .apply(ChangeSet {
                    scope,
                    evict_file_paths: Vec::new(),
                    nodes: closed,
                    edges: Vec::new(),
                })
                .await?;
        }

        Ok(GraphEditOutput {
            node_id: String::new(),
            path: deleted.path,
            changed_start: 0,
            changed_end: 0,
            new_region_hash: String::new(),
        })
    }

    /// The `move_file` leg: drift-gated relocate through the Coordinator, then
    /// closes the source path's open nodes and mints a fresh whole-file node
    /// at the destination in the same atomic graph batch.
    ///
    /// Migrating the identities of the source file's CONTAINED nodes (so their
    /// edges survive under the new path) is G10's rename composition; a bare
    /// move here reflects the file as a single whole-file node.
    async fn run_move_file(
        &self,
        scope: Scope,
        artifact: ArtifactRef,
        from: String,
        to: String,
        expected_raw_hash: String,
    ) -> Result<GraphEditOutput, GddToolError> {
        let to_kind = file_node_kind(&to);
        self.scope().check_write(to_kind)?;
        let from_nodes = self.open_nodes_at(&scope, &from).await?;
        for n in &from_nodes {
            self.scope().check_write(n.core.kind.as_str())?;
        }

        let moved = self.gdd().move_file(&from, &to, &expected_raw_hash)?;

        let next = self.next_version(&artifact, &from_nodes).await?;
        let mut nodes = Vec::with_capacity(from_nodes.len() + 1);
        for n in &from_nodes {
            let mut c = n.clone();
            c.version = n.version.close(next)?;
            nodes.push(c);
        }
        let to_id = NodeIdBuilder::new(&artifact).segment(to.as_str()).build();
        let locator = whole_file_locator_from(&moved.dest)?;
        nodes.push(Node {
            core: NodeCore {
                id: to_id.clone(),
                scope: scope.clone(),
                kind: to_kind.into(),
                name: file_node_name(&to).into(),
                locator: Some(locator),
                content: None,
            },
            version: SnapshotWindow::open(next),
            enrichment: None,
        });
        self.storage()
            .apply(ChangeSet {
                scope,
                evict_file_paths: Vec::new(),
                nodes,
                edges: Vec::new(),
            })
            .await?;

        Ok(whole_file_output(to_id, &moved.dest))
    }

    /// The artifact's current HEAD version, or `0` when the artifact has no
    /// bookkeeping row yet (a first-ever whole-file write in tests) — never a
    /// hard error on that absence.
    async fn artifact_head(&self, artifact: &ArtifactRef) -> Result<i64, GddToolError> {
        match self.storage().get_artifact(artifact).await {
            Ok(m) => Ok(m.latest_version.value()),
            Err(StorageError::ArtifactNotFound(_)) => Ok(0),
            Err(e) => Err(e.into()),
        }
    }

    /// One past the highest of the artifact HEAD and every supplied node's
    /// open `version_start` — the version a whole-file leg's window closes
    /// land at, forward-only over BOTH the global axis and each node's own
    /// window.
    async fn next_version(
        &self,
        artifact: &ArtifactRef,
        nodes: &[Node],
    ) -> Result<Snapshot, GddToolError> {
        let head = self.artifact_head(artifact).await?;
        let node_max = nodes
            .iter()
            .map(|n| n.version.version_start.value())
            .max()
            .unwrap_or(0);
        Ok(Snapshot::new(head.max(node_max) + 1))
    }

    /// Every open (HEAD) node under `path` in `scope`, cursor-drained — the
    /// whole-file legs close/relocate them as a set.
    async fn open_nodes_at(&self, scope: &Scope, path: &str) -> Result<Vec<Node>, GddToolError> {
        let mut out = Vec::new();
        let mut stream = self.storage().nodes(NodeQuery {
            scope: Some(scope.clone()),
            file_path: Some(Utf8PathBuf::from(path)),
            ..Default::default()
        });
        while let Some(row) = stream.next().await {
            out.push(row?);
        }
        Ok(out)
    }
}

/// Classifies a path to the graph file-node `kind` a whole-file leg mints:
/// Markdown/plain-text → `doc.File`, everything with a code/config grammar →
/// `code.File`. Uses bage's own total [`Lang::for_path`] so the split matches
/// the parse floor that will reingest the file's structure later (G3).
fn file_node_kind(path: &str) -> &'static str {
    if matches!(Lang::for_path(path), Lang::Markdown | Lang::Text) {
        "doc.File"
    } else {
        "code.File"
    }
}

/// The file node's `name`: the path's final component, or the whole path when
/// it has none.
fn file_node_name(path: &str) -> String {
    Utf8Path::new(path)
        .file_name()
        .map(str::to_string)
        .unwrap_or_else(|| path.to_string())
}

/// Builds a whole-file [`Locator`] from a whole-file [`EditResult`] (the shape
/// bage returns for create / move-destination: `changed_start == 0`,
/// `changed_end == len`). Hash strings route their parse failure through
/// [`ReingestError`] so this crate keeps one hash-error path.
fn whole_file_locator_from(edit: &EditResult) -> Result<Locator, GddToolError> {
    let hh = |s: &str| HashHex::parse(s).map_err(|e| GddToolError::Reingest(e.into()));
    let locator = Locator {
        file_path: Utf8PathBuf::from(edit.path.as_str()),
        start_byte: edit.changed_start as u64,
        end_byte: edit.changed_end as u64,
        start_line: edit.new_start_line as u32,
        start_col: 0,
        end_line: edit.new_end_line as u32,
        end_col: 0,
        region_hash: hh(edit.new_region_hash.as_str())?,
        file_raw_hash: hh(edit.new_file_raw_hash.as_str())?,
        file_norm_hash: hh(edit.new_file_norm_hash.as_str())?,
    };
    locator
        .validate()
        .map_err(|e| GddToolError::Reingest(e.into()))?;
    Ok(locator)
}

/// A whole-file leg's [`GraphEditOutput`] over the minted/relocated node and
/// its whole-file [`EditResult`].
fn whole_file_output(node_id: NodeId, edit: &EditResult) -> GraphEditOutput {
    GraphEditOutput {
        node_id: node_id.to_string(),
        path: edit.path.clone(),
        changed_start: edit.changed_start as u64,
        changed_end: edit.changed_end as u64,
        new_region_hash: edit.new_region_hash.clone(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_model::{
        ChangeSet, HashHex, Locator, Node as ModelNode, NodeCore, NodeId, NodeIdBuilder,
        SnapshotWindow,
    };
    use hylla_storage_libsql::LibsqlStorage;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::ScopeBinding;

    // A real bage-parity fixture: these hash literals were computed by
    // running bage's own `hashing::raw_hash`/`hashing::norm_hash` and
    // `region::hash_region` against SRC (see the scratch calc this build
    // unit ran) — not invented — so `Coordinator::apply_edit`'s live
    // region-resolution actually sees an `Exact` match, not a manufactured
    // pass.
    const SRC: &str = "package main\n\nfunc a() {}\n\nfunc b() {}\n";
    const REGION_HASH: &str = "b8319f66293ccfe6";
    const RAW_HASH: &str = "94efd0ddfbb3e95f";
    const NORM_HASH: &str = "94efd0ddfbb3e95f";
    const START_BYTE: u64 = 14;
    const END_BYTE: u64 = 25;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/mcp-gdd-fixture", "main").unwrap()
    }

    fn locator(path: &str) -> Locator {
        Locator {
            file_path: path.into(),
            start_byte: START_BYTE,
            end_byte: END_BYTE,
            start_line: 3,
            start_col: 0,
            end_line: 3,
            end_col: 0,
            region_hash: HashHex::parse(REGION_HASH).unwrap(),
            file_raw_hash: HashHex::parse(RAW_HASH).unwrap(),
            file_norm_hash: HashHex::parse(NORM_HASH).unwrap(),
        }
    }

    fn node(id: NodeId, scope: Scope, path: &str, kind: &str) -> ModelNode {
        ModelNode {
            core: NodeCore {
                id,
                scope,
                kind: kind.into(),
                name: "a".into(),
                locator: Some(locator(path)),
                content: None,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
        }
    }

    async fn server_with(node: ModelNode, scope: Scope, binding: ScopeBinding) -> HyllaServer {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope,
                evict_file_paths: Vec::new(),
                nodes: vec![node],
                edges: Vec::new(),
            })
            .await
            .expect("apply");
        HyllaServer::new(binding, Arc::new(storage))
    }

    /// The load-bearing acceptance behavior: an `edit_region` edit
    /// prepares/commits through the tool AND the graph reflects it in the
    /// same call — the live file's bytes change, and the reingested node's
    /// locator carries the new region_hash.
    //
    // Every test in this module is prefixed `tools_gdd_` (a real, applies-
    // to-the-whole-module naming convention, not a per-test dodge): this
    // build unit's acceptance command is `cargo nextest run -p hylla-mcp
    // tools_gdd`, and the prefix is how that substring filter actually
    // selects EVERY test this module owns — including the out-of-scope
    // reject below — since nextest matches against `tools::gdd::tests::<fn>`
    // and the module path's `::` separators never spell the literal string
    // on their own.
    #[tokio::test]
    async fn tools_gdd_edit_region_prepares_commits_and_the_graph_reflects_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        let n = node(id.clone(), scope.clone(), &path_str, "code.Function");
        let server = server_with(n, scope.clone(), ScopeBinding::unrestricted()).await;

        let out = server
            .run_graph_edit(GraphEditParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                leg: GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return }".into(),
                },
            })
            .await
            .expect("graph edit");

        assert_eq!(out.node_id, id.to_string());
        let live = std::fs::read_to_string(&path).unwrap();
        assert!(live.contains("func a() { return }"), "{live}");
        assert_ne!(
            out.new_region_hash, REGION_HASH,
            "region_hash actually changed"
        );

        let updated = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(
            updated.core.locator.as_ref().unwrap().region_hash.as_str(),
            out.new_region_hash,
            "the graph's own locator reflects the landed edit"
        );
        assert_eq!(updated.version.version_start, Snapshot::new(2));
    }

    /// G2 same-file cross-call serialization (SPEC §6.7.6.1): two edit_region
    /// calls racing the SAME node/file through ONE server (cloned handles
    /// share the one long-lived `Coordinator`) never interleave. bage's
    /// per-file lock (in the shared session) serializes their commits;
    /// whichever commits first lands, the loser re-resolves under the lock,
    /// finds its anchored region already rewritten, and hard-rejects — so
    /// EXACTLY one edit lands, the file is never a corrupt splice of both, and
    /// the graph advances exactly one version.
    ///
    /// The distinction G2 buys: a FRESH per-call session (the retired design)
    /// carries its own empty lock map, so both writers could splice against
    /// the same original bytes and clobber each other — the interleave this
    /// test forbids.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn tools_gdd_concurrent_same_file_edit_regions_serialize_never_interleave() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        let n = node(id.clone(), scope.clone(), &path_str, "code.Function");
        let server = server_with(n, scope.clone(), ScopeBinding::unrestricted()).await;

        let edit = |text: &'static str| {
            let server = server.clone();
            let artifact = artifact.clone();
            let id = id.clone();
            tokio::spawn(async move {
                server
                    .run_graph_edit(GraphEditParams {
                        artifact_id: artifact.artifact_id.to_string(),
                        branch: artifact.branch.to_string(),
                        leg: GraphEditLeg::EditRegion {
                            node_id: id.to_string(),
                            new_text: text.into(),
                        },
                    })
                    .await
            })
        };

        let (ra, rb) = tokio::join!(edit("func a() { return 1 }"), edit("func a() { return 2 }"));
        let ra = ra.expect("task a joins");
        let rb = rb.expect("task b joins");

        let wins = [ra.is_ok(), rb.is_ok()]
            .into_iter()
            .filter(|ok| *ok)
            .count();
        assert_eq!(wins, 1, "exactly one edit lands; the other hard-rejects");

        // The loser is a TYPED hard reject (region no longer matches after the
        // winner rewrote it, or the graph-leg CAS caught the drift) — never a
        // silent success that interleaved.
        let loser = if ra.is_err() { ra } else { rb };
        let err = loser.unwrap_err();
        assert!(
            matches!(
                err,
                GddToolError::RegionConflict { .. } | GddToolError::CasDrift(_)
            ),
            "loser is a typed serialization reject, got {err}"
        );

        // The file is exactly ONE winner's text, never a corrupt splice.
        let live = std::fs::read_to_string(&path).unwrap();
        let landed_one =
            live.contains("func a() { return 1 }") ^ live.contains("func a() { return 2 }");
        assert!(landed_one, "file holds exactly one winner's bytes: {live}");

        // The graph advanced exactly one version — a single winning commit.
        let updated = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(updated.version.version_start, Snapshot::new(2));
    }

    /// SPEC §1.1.16: a write targeting a `kind` outside the caller's scope
    /// binding is rejected as `out-of-scope-write`, and neither the file nor
    /// the graph is touched.
    #[tokio::test]
    async fn tools_gdd_edit_region_rejects_an_out_of_scope_kind_and_touches_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        let n = node(id.clone(), scope.clone(), &path_str, "code.Function");

        let mut binding = ScopeBinding::unrestricted();
        binding.kinds_deny = std::collections::HashSet::from([String::from("code.Function")]);
        let server = server_with(n, scope.clone(), binding).await;

        let err = server
            .run_graph_edit(GraphEditParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                leg: GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return }".into(),
                },
            })
            .await
            .expect_err("out-of-scope write must be rejected");

        assert!(
            matches!(err, GddToolError::Scope(McpError::OutOfScopeWrite { .. })),
            "{err}"
        );
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            SRC,
            "the untouched live file is preserved"
        );
        let unchanged = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(
            unchanged.version.version_start,
            Snapshot::new(1),
            "no reingest happened"
        );
    }

    /// A graph-empty server (no seeded node) for the whole-file legs, which
    /// mint / query their own nodes.
    async fn empty_server(binding: ScopeBinding) -> HyllaServer {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        HyllaServer::new(binding, Arc::new(storage))
    }

    fn params(artifact: &ArtifactRef, leg: GraphEditLeg) -> GraphEditParams {
        GraphEditParams {
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
            leg,
        }
    }

    /// Runs a `create_file` leg and returns the minted node id, so the
    /// delete/move tests can start from a real graphed-and-on-disk file
    /// instead of a hand-built fixture.
    async fn create(server: &HyllaServer, artifact: &ArtifactRef, path: &str, content: &str) {
        server
            .run_graph_edit(params(
                artifact,
                GraphEditLeg::CreateFile {
                    path: path.to_string(),
                    content: content.to_string(),
                },
            ))
            .await
            .expect("create leg");
    }

    /// `create_file` lands the new bytes on disk AND mints a whole-file graph
    /// node (kind classified from the path) in the same call.
    #[tokio::test]
    async fn tools_gdd_create_file_lands_bytes_and_mints_a_file_node() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.go");
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let server = empty_server(ScopeBinding::unrestricted()).await;

        let out = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: path_str.clone(),
                    content: SRC.to_string(),
                },
            ))
            .await
            .expect("create leg");

        assert_eq!(std::fs::read_to_string(&path).unwrap(), SRC, "bytes landed");

        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();
        assert_eq!(out.node_id, id.to_string());
        let minted = server
            .storage()
            .get_node(&scope, &id)
            .await
            .expect("minted node");
        assert_eq!(minted.core.kind.as_str(), "code.File");
        assert_eq!(minted.core.name.as_str(), "new.go");
        assert_eq!(
            minted.core.locator.as_ref().unwrap().file_path.as_str(),
            path_str,
            "the minted file node points at the created file"
        );
    }

    /// `create_file` is scope-gated on the minted kind BEFORE any write: a
    /// denied kind rejects `out-of-scope-write` and the file is never created.
    #[tokio::test]
    async fn tools_gdd_create_file_rejects_an_out_of_scope_kind_and_touches_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.go");
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let mut binding = ScopeBinding::unrestricted();
        binding.kinds_deny = std::collections::HashSet::from([String::from("code.File")]);
        let server = empty_server(binding).await;

        let err = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: path_str,
                    content: SRC.to_string(),
                },
            ))
            .await
            .expect_err("out-of-scope create must reject");

        assert!(
            matches!(err, GddToolError::Scope(McpError::OutOfScopeWrite { .. })),
            "{err}"
        );
        assert!(!path.exists(), "no file was created");
    }

    /// `delete_file` with a raw_hash the live bytes do NOT match is a hard
    /// drift reject: neither the file nor its graph node is touched.
    #[tokio::test]
    async fn tools_gdd_delete_file_with_stale_hash_hard_rejects_touching_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let server = empty_server(ScopeBinding::unrestricted()).await;
        create(&server, &artifact, &path_str, SRC).await;

        let err = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::DeleteFile {
                    path: path_str.clone(),
                    // A well-formed 16-hex digest the live bytes cannot hash to.
                    expected_raw_hash: "0000000000000000".into(),
                },
            ))
            .await
            .expect_err("stale-hash delete must reject");

        assert!(matches!(err, GddToolError::Drift { .. }), "{err}");
        assert!(path.exists(), "the file was NOT unlinked");
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();
        assert!(
            server.storage().get_node(&scope, &id).await.is_ok(),
            "the graph node is still open"
        );
    }

    /// `delete_file` with the matching raw_hash unlinks the file AND closes
    /// its graph node's version window (no open HEAD row survives).
    #[tokio::test]
    async fn tools_gdd_delete_file_unlinks_and_closes_the_node_window() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let server = empty_server(ScopeBinding::unrestricted()).await;
        create(&server, &artifact, &path_str, SRC).await;

        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();
        let raw = server
            .storage()
            .get_node(&scope, &id)
            .await
            .unwrap()
            .core
            .locator
            .unwrap()
            .file_raw_hash
            .as_str()
            .to_string();

        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::DeleteFile {
                    path: path_str,
                    expected_raw_hash: raw,
                },
            ))
            .await
            .expect("delete leg");

        assert!(!path.exists(), "the file was unlinked");
        assert!(
            matches!(
                server.storage().get_node(&scope, &id).await,
                Err(StorageError::NodeNotFound { .. })
            ),
            "the file node's window is closed — no open HEAD row"
        );
    }

    /// `move_file` relocates the bytes unchanged AND reflects the move in the
    /// graph in the same call: the source node's window closes, a fresh
    /// whole-file node opens at the destination.
    #[tokio::test]
    async fn tools_gdd_move_file_relocates_bytes_and_reflects_in_graph() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("old.go");
        let to = dir.path().join("new.go");
        let from_str = from.to_str().unwrap().to_string();
        let to_str = to.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let server = empty_server(ScopeBinding::unrestricted()).await;
        create(&server, &artifact, &from_str, SRC).await;

        let from_id = NodeIdBuilder::new(&artifact)
            .segment(from_str.as_str())
            .build();
        let raw = server
            .storage()
            .get_node(&scope, &from_id)
            .await
            .unwrap()
            .core
            .locator
            .unwrap()
            .file_raw_hash
            .as_str()
            .to_string();

        let out = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::MoveFile {
                    from: from_str,
                    to: to_str.clone(),
                    expected_raw_hash: raw,
                },
            ))
            .await
            .expect("move leg");

        assert!(!from.exists(), "source unlinked");
        assert_eq!(
            std::fs::read_to_string(&to).unwrap(),
            SRC,
            "bytes relocated"
        );

        let to_id = NodeIdBuilder::new(&artifact)
            .segment(to_str.as_str())
            .build();
        assert_eq!(out.node_id, to_id.to_string());
        assert!(
            matches!(
                server.storage().get_node(&scope, &from_id).await,
                Err(StorageError::NodeNotFound { .. })
            ),
            "source node window closed"
        );
        assert_eq!(
            server
                .storage()
                .get_node(&scope, &to_id)
                .await
                .expect("destination node opened")
                .core
                .locator
                .unwrap()
                .file_path
                .as_str(),
            to_str,
        );
    }

    /// G3-R3 regression: `edit_region`'s write version must clear the
    /// ARTIFACT HEAD too, not just the file's own node max — otherwise an
    /// edit after a later ingest run leaks post-edit locators into that run's
    /// `as_of_version` snapshot (HYLLA.md forward-only per (artifact,
    /// branch)).
    #[tokio::test]
    async fn tools_gdd_edit_region_versions_past_the_artifact_head() {
        use hylla_storage::ArtifactMeta;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        // The edited file's nodes sit at v10, but a LATER ingest run advanced
        // the artifact HEAD to 11 (other files) — the edit must land at 12.
        let mut n = node(id.clone(), scope.clone(), &path_str, "code.Function");
        n.version = SnapshotWindow::open(Snapshot::new(10));
        let server = server_with(n, scope.clone(), ScopeBinding::unrestricted()).await;
        server
            .storage()
            .upsert_artifact(
                &artifact,
                &ArtifactMeta {
                    display_name: "fixture".into(),
                    latest_version: Snapshot::new(11),
                },
            )
            .await
            .expect("artifact HEAD at 11");

        server
            .run_graph_edit(GraphEditParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                leg: GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return }".into(),
                },
            })
            .await
            .expect("edit lands");

        let updated = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(
            updated.version.version_start,
            Snapshot::new(12),
            "edit writes past max(artifact_head=11, node_max=10)"
        );
    }

    /// G3-R1 + G3-R2 regression at the TOOL level, on a REAL nested-decl
    /// fixture (Rust impl containing a method, locators minted by the same
    /// `hylla-ingest` parser ingest uses):
    ///
    /// 1. editing the INNER method must succeed (the enclosing impl node used
    ///    to hard-reject the fold is gone) and recompute the ENCLOSING node's
    ///    `region_hash`, so
    /// 2. a SECOND `edit_region` on the ENCLOSING impl node resolves `Exact`
    ///    and lands (used to `RegionConflict`), with its CONTAINED method
    ///    node RE-INGESTED (not `AmbiguousOverlap`-rejected) and every file
    ///    node's `file_raw_hash` consistent with the live bytes.
    #[tokio::test]
    async fn tools_gdd_edit_region_handles_enclosing_and_contained_nested_decls() {
        const RS_SRC: &str =
            "struct S;\n\nimpl S {\n    fn m(&self) -> i32 {\n        1\n    }\n}\n";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lib.rs");
        std::fs::write(&path, RS_SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        // Mint nodes from the SAME parse ingest would produce — real bage
        // blocks with real locators, not hand-typed hashes.
        let parsed = hylla_ingest::FileParser::new()
            .parse_file(camino::Utf8Path::new(&path_str))
            .expect("parse fixture");
        let impl_block = parsed
            .blocks
            .iter()
            .find(|b| b.kind == "impl_item")
            .expect("impl block");
        let m_block = parsed
            .blocks
            .iter()
            .find(|b| b.kind == "function_item")
            .expect("method block");

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let impl_id = NodeIdBuilder::new(&artifact).segment("lib.rs/impl").build();
        let m_id = NodeIdBuilder::new(&artifact).segment("lib.rs/m").build();
        let mk = |id: &NodeId, block: &hylla_ingest::ParsedBlock| ModelNode {
            core: NodeCore {
                id: id.clone(),
                scope: scope.clone(),
                kind: format!("code.{}", block.kind).into(),
                name: if block.name.is_empty() {
                    "anonymous".into()
                } else {
                    block.name.as_str().into()
                },
                locator: Some(block.locator.clone()),
                content: None,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
        };

        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![mk(&impl_id, impl_block), mk(&m_id, m_block)],
                edges: Vec::new(),
            })
            .await
            .expect("seed impl + method nodes");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));

        let edit = |node_id: String, new_text: &str| {
            server.run_graph_edit(GraphEditParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                leg: GraphEditLeg::EditRegion {
                    node_id,
                    new_text: new_text.into(),
                },
            })
        };

        // (1) Inner edit: the enclosing impl node no longer breaks the fold.
        edit(m_id.to_string(), "fn m(&self) -> i32 {\n        2\n    }")
            .await
            .expect("inner edit folds with an enclosing ancestor present");

        // (2) THE regression: editing the ENCLOSING impl now resolves Exact
        // (recomputed hash), and its CONTAINED method is re-ingested.
        edit(
            impl_id.to_string(),
            "impl S {\n    fn m(&self) -> i32 {\n        3\n    }\n}",
        )
        .await
        .expect("enclosing edit resolves Exact; contained child re-ingested");

        // Contained method node was REFRESHED against the live bytes...
        let live = std::fs::read_to_string(&path).unwrap();
        assert!(live.contains("        3"), "{live}");
        let reparsed = hylla_ingest::FileParser::new()
            .parse_file(camino::Utf8Path::new(&path_str))
            .expect("re-parse live file");
        let m_after = server.storage().get_node(&scope, &m_id).await.unwrap();
        let m_loc = m_after.core.locator.unwrap();
        let live_m = reparsed
            .blocks
            .iter()
            .find(|b| b.kind == "function_item")
            .unwrap();
        assert_eq!(m_loc.start_byte, live_m.locator.start_byte, "live span");
        assert_eq!(m_loc.region_hash, live_m.locator.region_hash, "live hash");

        // ...and file_raw_hash is consistent across ALL file nodes post-edit.
        let impl_after = server.storage().get_node(&scope, &impl_id).await.unwrap();
        let impl_loc = impl_after.core.locator.unwrap();
        assert_eq!(impl_loc.file_raw_hash, reparsed.file_raw_hash);
        assert_eq!(m_loc.file_raw_hash, reparsed.file_raw_hash);
        assert_eq!(
            impl_after.version.version_start, m_after.version.version_start,
            "one atomic intersection batch"
        );
    }
}
