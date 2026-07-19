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
//! into the graph as a working-band op set via
//! `hylla_gdd::reingest::reingest_intersection_working_set`, landed through one
//! atomic `advance_working_set` (DL-5/DL-9/DL-11 — mid-session in-place
//! advances + contained-child closes, no committed mint) so the graph reflects
//! the edit in the same call. Sharing one coordinator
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
use hylla_gdd::reingest::reingest_intersection_working_set;
use hylla_gdd::resolve::InMemoryLocatorResolver;
use hylla_gdd::{CoordinatorError, EditResult, Lang, ReingestError};
use hylla_model::{
    ArtifactRef, HashHex, Locator, Node, NodeCore, NodeId, NodeIdBuilder, NodeQuery, Scope,
    Snapshot, SnapshotWindow,
};
use hylla_settings::TrustDecision;
use hylla_storage::{
    StorageError, WorkingAdvanceConflict, WorkingClose, WorkingOpen, WorkingSetOp,
};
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
    /// binding, OR the target repo path is not `Trusted` (DL-1/DL-10/DL-12) —
    /// both reuse [`McpError`]'s canonical typed shapes (`out-of-scope-write`,
    /// `trust_required`) rather than locally-duplicated variants, so their
    /// wire mapping stays single-sourced in `error.rs`.
    #[error(transparent)]
    Scope(#[from] McpError),
    /// The persisted trust lookup itself failed (settings.db driver error, or
    /// a canonicalized path that is somehow root/relative — both fail LOUD, an
    /// unverifiable trust answer is never coerced to `Trusted`).
    #[error(transparent)]
    Trust(#[from] hylla_settings::SettingsError),
    /// Canonicalizing a leg's target path (to close the symlink escape BEFORE
    /// the lexical trust check, DL-12) failed for a reason other than the leaf
    /// not yet existing (which the gate tolerates by anchoring on the existing
    /// parent). The path cannot be safely trust-checked, so the leg fails LOUD
    /// rather than proceeding against an unresolved path.
    #[error("cannot canonicalize target path {path:?} for the trust check: {source}")]
    TrustPath {
        /// The raw path that could not be canonicalized.
        path: String,
        /// The underlying IO failure.
        #[source]
        source: std::io::Error,
    },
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
    /// DL-5/DL-11: the graph-leg WORKING-BAND compare-and-set rejected the
    /// intersection fold. Between the pre-edit graph read and the atomic
    /// [`hylla_storage::Storage::advance_working_set`], one of the edited file's
    /// open rows drifted its working snapshot / `region_hash`, was evicted, or
    /// broke the one-open-row invariant. Branched from the typed
    /// [`WorkingAdvanceConflict`] discriminant (never string-matched); the file
    /// edit already landed on disk, so the graph fold is refused LOUD rather
    /// than silently orphaning it — the caller re-resolves against current state
    /// and retries.
    #[error("graph-leg working-advance conflict on node {id}: {conflict}")]
    WorkingAdvance {
        /// The node whose open row failed the working-band compare-and-set.
        id: NodeId,
        /// The typed, branchable conflict discriminant.
        conflict: WorkingAdvanceConflict,
    },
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
    /// F3: a whole-file leg encountered an OPEN node whose working band is
    /// AHEAD of the artifact's committed head band — a structurally impossible
    /// state (an open row can only live in the current committed band or a
    /// working sub-seq WITHIN it, never a band the artifact has not committed
    /// to). Fail LOUD naming the mismatch rather than the old
    /// `filter(band == head)` that SILENTLY dropped the row from the
    /// next-working seq computation and could mint a colliding snapshot.
    #[error("node {id} sits in working band {node_band}, ahead of artifact head band {head_band}")]
    BandAhead {
        /// The node whose band is ahead of head.
        id: NodeId,
        /// The offending node's committed band index.
        node_band: i64,
        /// The artifact's current committed head band.
        head_band: i64,
    },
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
                self.run_edit_region(scope, node_id, new_text).await
            }
            GraphEditLeg::CreateFile { path, content } => {
                self.run_create_file(scope, artifact, path, content).await
            }
            GraphEditLeg::DeleteFile {
                path,
                expected_raw_hash,
            } => self.run_delete_file(scope, path, expected_raw_hash).await,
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
    /// scope, resolve its locator, run `Coordinator::apply_edit`, then fold the
    /// result into the graph as a GDD WORKING-BAND op set
    /// (`reingest_intersection_working_set`) — every open node of the edited
    /// file, not just the one bage rewrote (§6.7.5:1623) — landed through ONE
    /// atomic `advance_working_set` (DL-5/DL-9/DL-11). A mid-session edit
    /// advances the file's open rows IN PLACE (no per-edit committed mint, no
    /// per-edit history row); a contained-child deletion closes in the SAME
    /// fold. Per-node CAS (working snapshot + `region_hash`) closes the TOCTOU
    /// between the pre-edit read and the write — drift is a LOUD typed
    /// [`GddToolError::WorkingAdvance`], never a silent orphan of the landed
    /// file edit. Per-artifact serialization is structural: the shared
    /// `Coordinator`'s bage per-file lock serializes same-file edits, and the
    /// adapter's single-connection `IMMEDIATE` `advance_working_set` transaction
    /// serializes the graph leg (F3, "single-conn storage") — a loser sees the
    /// winner's advanced seq and fails the CAS loud.
    async fn run_edit_region(
        &self,
        scope: Scope,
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

        // DL-1/DL-10/DL-12: refuse an untrusted repo BEFORE the coordinator
        // touches disk. Canonicalizes the node's real file path first, so a
        // symlinked path cannot escape the trusted subtree.
        self.trust_gate(locator.file_path.as_str()).await?;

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

        // Fold the edit into a WORKING-BAND op set (DL-5/DL-9/DL-11) instead of
        // a committed `apply_cas` mint: each surviving node advances IN PLACE
        // (first-edit-vs-in-place inferred by the adapter from the open row's
        // band), each deleted contained child closes at `working(N, next seq)`,
        // all in ONE atomic `advance_working_set`. Every op carries its own
        // pre-edit CAS (working snapshot + `region_hash`), so a drifted row
        // rejects LOUD rather than silently orphaning the landed file edit.
        let ops = reingest_intersection_working_set(
            scope,
            &node_id,
            &file_nodes,
            &edit_result,
            &applied.post_bytes,
        )?;
        self.storage()
            .advance_working_set(ops)
            .await
            .map_err(map_working_set_err)?;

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
    ///
    /// The node opens at `working(head_band, 1)` — a mid-session WORKING
    /// snapshot inside the artifact's CURRENT committed band, NEVER a fresh
    /// committed mint (DL-9/DL-11): a whole-file create is an uncommitted edit
    /// that `hylla_gdd_commit` re-stamps into band `head_band+1` later. Opening
    /// at the working band keeps the create VISIBLE at HEAD yet absent from any
    /// prior committed `as_of` read.
    async fn run_create_file(
        &self,
        scope: Scope,
        artifact: ArtifactRef,
        path: String,
        content: String,
    ) -> Result<GraphEditOutput, GddToolError> {
        // DL-1/DL-10/DL-12: refuse an untrusted repo BEFORE bage writes bytes.
        self.trust_gate(&path).await?;
        let kind = file_node_kind(&path);
        self.scope().check_write(kind)?;

        let node_id = NodeIdBuilder::new(&artifact).segment(path.as_str()).build();

        // V7 divergence guard: reject a create over an identity that ALREADY has
        // an open row BEFORE bage touches disk, so a graph-leg conflict never
        // strands created bytes on disk with no graph node (the F2 disk/graph
        // divergence class). This moves the common conflict AHEAD of the disk
        // mutation; the atomic `Open` op below re-checks open-row absence under
        // the write lock, so a row appearing between this pre-check and the fold
        // is still caught LOUD (`AlreadyOpen`), leaving at most the same
        // file-first residual `edit_region` accepts.
        if self.storage().get_node(&scope, &node_id).await.is_ok() {
            return Err(GddToolError::Exists { path });
        }

        // Whole-file legs run through the same server-owned coordinator (G2):
        // one durable WAL home + one per-file lock map for every leg. Runs AFTER
        // the pre-check so the common reject never leaves created bytes behind.
        let edit = self.gdd().create_file(&path, &content)?;

        // Open ABOVE any CLOSED history this identity already holds in the band
        // (a prior create→delete on the same path), not blindly at seq 1: a
        // fixed seq-1 open would overlap / resurrect a closed delete row (V2b-F1).
        let start = self
            .next_working(&artifact, &scope, &[], std::slice::from_ref(&node_id))
            .await?;
        let locator = whole_file_locator_from(&edit)?;
        let node = Node {
            core: NodeCore {
                id: node_id.clone(),
                scope: scope.clone(),
                kind: kind.into(),
                name: file_node_name(&path).into(),
                locator: Some(locator),
                content: None,
                veracity: None,
            },
            version: SnapshotWindow::open(start),
            enrichment: None,
        };

        // Graph leg: OPEN a fresh working-band row via `advance_working_set`, NOT
        // `apply`. `apply`'s V7 committed-only guard TYPED-REJECTS a working-band
        // `version_start` once the artifact has committed history (head band
        // >= 1) — the common post-ingest path — so a create-after-ingest went
        // through `apply` would fail structurally. The `Open` op writes the
        // working row directly (DL-9).
        self.storage()
            .advance_working_set(vec![WorkingSetOp::Open(WorkingOpen { node })])
            .await
            .map_err(map_working_set_err)?;

        Ok(whole_file_output(node_id, &edit))
    }

    /// The `delete_file` leg: closes the version window of every open node under
    /// the path via a WORKING-BAND fold, THEN drift-gated unlinks through the
    /// Coordinator — graph-close BEFORE the destructive disk op.
    ///
    /// Routed through `advance_working_set` [`WorkingSetOp::Close`], NEVER `apply`
    /// (mirrors `move`'s source-close): `apply`'s V7 committed-only guard
    /// TYPED-REJECTS a node whose open row carries a WORKING-band `version_start`
    /// — the created-or-edited-after-ingest class (`working(1, seq)`) — so a
    /// delete-after-ingest driven through `apply` would fail the graph write AFTER
    /// the disk unlink, unlinking the file then leaving the node open at HEAD
    /// (the F2 disk/graph divergence). Each node's `Close` CAS-anchors its OWN
    /// open row's snapshot + `region_hash` and closes at its OWN derived
    /// `working(N, seq+1)` (a committed open row closes at `working(N, 1)`; an
    /// already-working row — a create/edit this session — at `working(N, seq+1)`),
    /// so a created-this-session node closes cleanly too. NO successor row (DL-11):
    /// the deletion is VISIBLE at HEAD yet the node stays readable at any prior
    /// committed `as_of`; `hylla_gdd_commit` re-stamps the band later.
    ///
    /// Ordering is divergence-free (never `move`'s file-first residual): (1) an
    /// UNLOCATED node fails LOUD before ANY mutation; (2) [`Self::gdd`]'s
    /// non-destructive [`hylla_gdd::Coordinator::verify_raw_hash`] hard-rejects a
    /// stale `expected_raw_hash` touching NEITHER graph NOR disk; (3) the atomic
    /// working-band fold closes the graph — a rejected fold (CAS drift) leaves the
    /// file PRESENT and the node OPEN; (4) only then does bage unlink. Every open
    /// node's kind is scope-gated BEFORE any mutation (SPEC §1.1.16).
    async fn run_delete_file(
        &self,
        scope: Scope,
        path: String,
        expected_raw_hash: String,
    ) -> Result<GraphEditOutput, GddToolError> {
        // DL-1/DL-10/DL-12: refuse an untrusted repo BEFORE the drift gate /
        // graph close / disk unlink — no state is read or mutated first.
        self.trust_gate(&path).await?;
        let nodes = self.open_nodes_at(&scope, &path).await?;
        // Scope-gate every kind before ANY mutation (SPEC §1.1.16).
        for n in &nodes {
            self.scope().check_write(n.core.kind.as_str())?;
        }

        // Build the working-band CLOSE fold BEFORE touching disk: an UNLOCATED
        // node (no `region_hash` to CAS) is a typed fail-loud HERE, ahead of the
        // unlink (mirrors `move`'s source-close). Each open row closes at its own
        // derived working snapshot via the CAS on its current snapshot + hash.
        let mut ops = Vec::with_capacity(nodes.len());
        for n in &nodes {
            let region_hash = n
                .core
                .locator
                .as_ref()
                .ok_or_else(|| GddToolError::NotByteAddressable(n.core.id.to_string()))?
                .region_hash
                .clone();
            ops.push(WorkingSetOp::Close(WorkingClose {
                scope: scope.clone(),
                id: n.core.id.clone(),
                expected_snapshot: n.version.version_start,
                expected_region_hash: region_hash,
            }));
        }

        // Drift gate WITHOUT unlinking, ahead of the graph close: a stale hash
        // rejects touching neither graph nor disk (keeps the graph node open on
        // drift), so the close below never fires on a drifted delete.
        self.gdd().verify_raw_hash(&path, &expected_raw_hash)?;

        // Graph close BEFORE the disk unlink: a rejected working-band fold leaves
        // the file present AND the node open — never a stranded unlink. Empty when
        // no graph node exists under the path (a bare on-disk file); then only the
        // unlink runs and no graph reject is possible.
        if !ops.is_empty() {
            self.storage()
                .advance_working_set(ops)
                .await
                .map_err(map_working_set_err)?;
        }

        // Disk unlink LAST — only after the graph close committed. bage re-checks
        // the drift gate under its per-file lock; an external writer racing the
        // tiny window since `verify_raw_hash` is the file-first residual every leg
        // tolerates (V7 reconcile backstop), never a single-writer divergence.
        let deleted = self.gdd().delete_file(&path, &expected_raw_hash)?;

        Ok(GraphEditOutput {
            node_id: String::new(),
            path: deleted.path,
            changed_start: 0,
            changed_end: 0,
            new_region_hash: String::new(),
        })
    }

    /// The `move_file` leg: drift-gated relocate through the Coordinator, then a
    /// SINGLE atomic working-band fold (`advance_working_set`) that CLOSEs the
    /// source path's open nodes and OPENs a fresh whole-file node at the
    /// destination — never `apply` (whose V7 committed-only guard rejects a
    /// working-band open once the artifact has committed history, the create/
    /// move-after-ingest break this unit fixes).
    ///
    /// Migrating the identities of the source file's CONTAINED nodes (so their
    /// edges survive under the new path) is G10's rename composition; a bare
    /// move here reflects the file as a single whole-file node.
    ///
    /// The destination OPENs at [`Self::next_working`] (a WORKING snapshot in the
    /// current committed band, above the source seqs AND any closed dest history,
    /// V2b-F1); each source CLOSEs at its OWN `working(N, seq+1)` derived by the
    /// fold — for the common single-source relocate these coincide, so the source
    /// closes exactly where the destination opens. A mid-session relocate, NEVER a
    /// committed mint (DL-9); `hylla_gdd_commit` re-stamps the band later.
    async fn run_move_file(
        &self,
        scope: Scope,
        artifact: ArtifactRef,
        from: String,
        to: String,
        expected_raw_hash: String,
    ) -> Result<GraphEditOutput, GddToolError> {
        // DL-1/DL-10/DL-12: BOTH endpoints must be trusted — a relocate reads
        // the source AND writes bytes at the destination — checked BEFORE any
        // coordinator/disk op.
        self.trust_gate(&from).await?;
        self.trust_gate(&to).await?;
        let to_kind = file_node_kind(&to);
        self.scope().check_write(to_kind)?;
        let from_nodes = self.open_nodes_at(&scope, &from).await?;
        for n in &from_nodes {
            self.scope().check_write(n.core.kind.as_str())?;
        }

        let to_id = NodeIdBuilder::new(&artifact).segment(to.as_str()).build();

        // V7 divergence guard (as `create_file`): reject a move whose
        // DESTINATION identity already has an open row BEFORE bage relocates on
        // disk, so a graph-leg conflict never strands relocated bytes.
        if self.storage().get_node(&scope, &to_id).await.is_ok() {
            return Err(GddToolError::Exists { path: to });
        }

        // V7: the disk relocate precedes the uncommitted graph fold below; a
        // source-row drift between the `open_nodes_at` read and the atomic fold
        // is refused LOUD (`WorkingAdvance`) after the relocate landed — the same
        // file-first residual `edit_region` accepts. Full two-phase rollback is
        // routed to V7 (F2), out of scope here.
        let moved = self.gdd().move_file(&from, &to, &expected_raw_hash)?;

        // The destination identity may hold CLOSED history (a move INTO a
        // previously-deleted path): `to_id` rides as a `fresh_ids` consult so its
        // open lands ABOVE that closed window AND above the source seqs (V2b-F1).
        let next = self
            .next_working(&artifact, &scope, &from_nodes, std::slice::from_ref(&to_id))
            .await?;
        let locator = whole_file_locator_from(&moved.dest)?;
        let dest = Node {
            core: NodeCore {
                id: to_id.clone(),
                scope: scope.clone(),
                kind: to_kind.into(),
                name: file_node_name(&to).into(),
                locator: Some(locator),
                content: None,
                veracity: None,
            },
            version: SnapshotWindow::open(next),
            enrichment: None,
        };

        // ONE atomic working-band fold (DL-9/DL-11): CLOSE each source open row +
        // OPEN the destination, all-or-nothing. Routed through
        // `advance_working_set`, NOT `apply` — a source CREATED-then-moved carries
        // a working `version_start` `apply`'s V7 guard rejects, and the
        // destination is a working-band OPEN `apply` rejects once the artifact has
        // committed history. Each source Close CAS-anchors its own open row's
        // snapshot + `region_hash` (whole-file/contained source nodes are always
        // located); a lone unlocated source is a typed fail-loud.
        let mut ops = Vec::with_capacity(from_nodes.len() + 1);
        for n in &from_nodes {
            let region_hash = n
                .core
                .locator
                .as_ref()
                .ok_or_else(|| GddToolError::NotByteAddressable(n.core.id.to_string()))?
                .region_hash
                .clone();
            ops.push(WorkingSetOp::Close(WorkingClose {
                scope: scope.clone(),
                id: n.core.id.clone(),
                expected_snapshot: n.version.version_start,
                expected_region_hash: region_hash,
            }));
        }
        ops.push(WorkingSetOp::Open(WorkingOpen { node: dest }));
        self.storage()
            .advance_working_set(ops)
            .await
            .map_err(map_working_set_err)?;

        Ok(whole_file_output(to_id, &moved.dest))
    }

    /// The artifact's current COMMITTED band — the version index a whole-file
    /// working leg mints its `working(band, seq)` snapshots WITHIN. Reads the
    /// recorded `latest_version`'s [`Snapshot::band`] (`0` when no artifact row
    /// exists yet — a first-ever whole-file write in tests), NEVER a raw scaled
    /// value: a working seq lives BELOW committed band `band+1`, so it must
    /// anchor on the band index, not `band*SCALE`. Absent-row is `0`, never a
    /// hard error.
    async fn artifact_head_band(&self, artifact: &ArtifactRef) -> Result<i64, GddToolError> {
        match self.storage().get_artifact(artifact).await {
            Ok(m) => Ok(m.latest_version.band()),
            Err(StorageError::ArtifactNotFound(_)) => Ok(0),
            Err(e) => Err(e.into()),
        }
    }

    /// The next WORKING snapshot a whole-file close/insert leg lands at:
    /// `working(band, seq)` in the artifact's current committed `band`, with
    /// `seq` one past the highest working sub-seq CONSUMED in `band` by either
    /// source (`1` when none is). Strictly forward of every touched row yet
    /// BELOW committed band `band+1` — a mid-session WORKING mutation, never a
    /// committed mint (DL-9/DL-11); `hylla_gdd_commit` promotes the band later.
    ///
    /// The band is CLAMPED to `>= 1` (DL-70 ruling 6 + DL-69 ruling 1): working
    /// bands start at N=1, so a fresh / band-0 corpus (`artifact_head_band == 0`,
    /// no committed ingest yet) mints `working(1, seq)`, never `working(0, seq)`
    /// — a `working(0, seq)` value (1..SCALE-1) is now LEGACY-COMMITTED content
    /// the single-source `is_gdd_working_band` predicate treats as committed, so
    /// the storage Open leg would typed-reject it (`NonWorkingOpenSnapshot`). An
    /// already-ingested artifact (head band `N >= 1`) is unaffected: `max(N, 1)
    /// == N`, so create/move/edit-after-ingest keep minting `working(N, seq)` in
    /// the committed head band (NOT `N+1` — a working edit lives WITHIN the
    /// current committed band; `promote_working` re-stamps it to `(N+1)*SCALE`
    /// at commit).
    /// Seq exhaustion (`seq >= SCALE`) fails LOUD through [`Snapshot::working`]'s
    /// range guard, never wraps.
    ///
    /// TWO consumed-seq sources, because `apply()`'s upsert guard only sees the
    /// single OPEN row per identity (apply.rs `close_open_node_window`) — a
    /// whole-file leg must additionally consult CLOSED history to avoid V2b-F1:
    /// - `nodes`: the OPEN rows this leg closes/relocates. An open row's
    ///   `version_start` IS its identity's max consumed seq (the open row is
    ///   always the latest row for its identity), so no closed-history read is
    ///   needed for these.
    /// - `fresh_ids`: identities being (re)OPENED at a path (a create, or a
    ///   move destination). These have NO open row but MAY carry CLOSED
    ///   history (a prior create→delete on the same path); [`Storage`]'s
    ///   `max_working_seq_in_band` reports the max seq those closed rows
    ///   already occupy so the fresh open lands strictly ABOVE them — never
    ///   overlapping a closed delete window nor resurrecting it through the
    ///   `ON CONFLICT(...,version_start)` upsert.
    ///
    /// F3: an OPEN `node` whose band is AHEAD of `band` is a
    /// [`GddToolError::BandAhead`] fail-loud reject, not the old silent
    /// `filter(band == head)` drop (which could omit a row from the max and
    /// mint a colliding seq). Bands strictly BELOW head are stale history and
    /// contribute nothing to the current band's seq.
    ///
    /// [`Storage`]: hylla_storage::Storage
    async fn next_working(
        &self,
        artifact: &ArtifactRef,
        scope: &Scope,
        nodes: &[Node],
        fresh_ids: &[NodeId],
    ) -> Result<Snapshot, GddToolError> {
        // Clamp to band >= 1 (DL-70 r6): a fresh/band-0 corpus mints working(1,
        // seq); an ingested artifact's head band N (>= 1) is unchanged.
        let band = self.artifact_head_band(artifact).await?.max(1);
        let mut max_seq = 0;
        for n in nodes {
            let s = n.version.version_start;
            if s.band() > band {
                return Err(GddToolError::BandAhead {
                    id: n.core.id.clone(),
                    node_band: s.band(),
                    head_band: band,
                });
            }
            if s.band() == band {
                max_seq = max_seq.max(s.value() % Snapshot::SCALE);
            }
        }
        for id in fresh_ids {
            if let Some(seq) = self
                .storage()
                .max_working_seq_in_band(scope, id, band)
                .await?
            {
                max_seq = max_seq.max(seq);
            }
        }
        Ok(Snapshot::working(band, max_seq + 1)?)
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

    /// DL-1/DL-10/DL-12 trust gate: REFUSES a GDD leg whose target filesystem
    /// path is not explicitly `Trusted`, BEFORE any coordinator/disk mutation.
    ///
    /// Order is load-bearing: `fs::canonicalize` FIRST (resolving symlinks +
    /// `..` to the real existing path), THEN [`TrustGate::decision`]. The trust
    /// table matches purely LEXICALLY (A4), so a raw `/trusted/link/evil.go`
    /// where `link` symlinks outside the tree would lexically resolve
    /// `Trusted`; canonicalizing first collapses that escape. A not-yet-existing
    /// leaf (create / move-destination) anchors on its existing PARENT so the
    /// prefix's symlinks are still resolved ([`canonicalize_for_trust`]).
    ///
    /// `Unknown` (no recorded consent) AND `Denied` BOTH refuse with the typed
    /// [`McpError::UntrustedRepo`] (`trust_required` wire tag) — a headless
    /// Hylla-spawned agent has no TTY and can never self-grant. An ABSENT gate
    /// (`self.trust() == None`) is treated as `Unknown`: GDD fails CLOSED until
    /// a trust store is wired, never open.
    async fn trust_gate(&self, path: &str) -> Result<(), GddToolError> {
        let canonical = canonicalize_for_trust(path)?;
        let decision = match self.trust() {
            Some(gate) => gate.decision(&canonical).await?,
            None => TrustDecision::Unknown,
        };
        match decision {
            TrustDecision::Trusted => Ok(()),
            denied_or_unknown => Err(GddToolError::Scope(McpError::UntrustedRepo {
                path: canonical.into_string(),
                decision: denied_or_unknown,
            })),
        }
    }
}

/// Canonicalizes `path` to its real on-disk form (resolving symlinks + `..`)
/// for the DL-12 trust check. A create / move-destination leaf need not exist
/// yet: on `NotFound`, canonicalize the existing PARENT (which resolves every
/// symlink in the prefix — the escape vector) and re-attach the not-yet-present
/// final component. Any other IO failure — or a non-UTF-8 canonical path — is a
/// LOUD [`GddToolError::TrustPath`]; an unresolvable path is never trust-checked
/// against its raw (potentially symlinked) form.
fn canonicalize_for_trust(path: &str) -> Result<Utf8PathBuf, GddToolError> {
    let raw = std::path::Path::new(path);
    let real = match std::fs::canonicalize(raw) {
        Ok(p) => p,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let parent = raw.parent().ok_or_else(|| GddToolError::TrustPath {
                path: path.to_string(),
                source: std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "no parent directory to anchor the trust check on",
                ),
            })?;
            let file = raw.file_name().ok_or_else(|| GddToolError::TrustPath {
                path: path.to_string(),
                source: std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "path has no final component",
                ),
            })?;
            std::fs::canonicalize(parent)
                .map_err(|source| GddToolError::TrustPath {
                    path: path.to_string(),
                    source,
                })?
                .join(file)
        }
        Err(source) => {
            return Err(GddToolError::TrustPath {
                path: path.to_string(),
                source,
            });
        }
    };
    Utf8PathBuf::from_path_buf(real).map_err(|bad| GddToolError::TrustPath {
        path: bad.to_string_lossy().into_owned(),
        source: std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "canonical path is not valid UTF-8",
        ),
    })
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

/// Maps an [`Storage::advance_working_set`] failure into the tool's typed error:
/// a working-band CAS drift keeps its branchable [`GddToolError::WorkingAdvance`]
/// (`id` + `conflict` — incl. `AlreadyOpen` for an open-leg clobber the caller
/// re-resolves against), every other storage failure stays opaque
/// [`GddToolError::Storage`]. One place so the three legs that drive
/// `advance_working_set` (edit_region fold, create, move) branch identically.
///
/// [`Storage::advance_working_set`]: hylla_storage::Storage::advance_working_set
fn map_working_set_err(e: StorageError) -> GddToolError {
    match e {
        StorageError::WorkingAdvance { id, conflict } => {
            GddToolError::WorkingAdvance { id, conflict }
        }
        other => GddToolError::Storage(other),
    }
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
        SnapshotPredicate, SnapshotWindow,
    };
    use hylla_settings::{SettingsDb, TrustKind};
    use hylla_storage_libsql::LibsqlStorage;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::{ScopeBinding, TrustGate};

    /// A [`TrustGate`] that trusts the CANONICALIZED system temp dir, so every
    /// gdd test's `tempfile::tempdir()` path resolves `Trusted` through the T2
    /// gate (the trusted-repo pass-through, DL-1). Canonicalized on the STORED
    /// side too so the macOS `/var`→`/private/var` symlink matches the tool's
    /// own canonicalized query.
    async fn temp_trust() -> TrustGate {
        let db = SettingsDb::open_in_memory().await.expect("settings db");
        let canon = std::fs::canonicalize(std::env::temp_dir()).expect("canonicalize temp dir");
        let utf8 = Utf8PathBuf::from_path_buf(canon).expect("utf8 temp dir");
        db.trust_set(&utf8, TrustKind::Dir, TrustDecision::Trusted)
            .await
            .expect("trust temp dir");
        TrustGate::new(db)
    }

    /// A [`TrustGate`] over an EMPTY trust table: every path resolves `Unknown`
    /// — the headless-agent refusal path (DL-1/DL-10).
    async fn empty_trust() -> TrustGate {
        TrustGate::new(SettingsDb::open_in_memory().await.expect("settings db"))
    }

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
                veracity: None,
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
        HyllaServer::new(binding, Arc::new(storage)).with_trust(temp_trust().await)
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
        // Seeded committed (band-0, `Snapshot::new(1)`); `apply` rejects a true
        // working row, so the row starts committed and the FIRST edit close+mints
        // its working successor (DL-71 first-edit leg).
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
        // The committed row (band 0) takes the FIRST-EDIT leg: it closes at the
        // working band and mints its working successor working(1, 1) — never an
        // in-place mutation of committed content, never a committed mint.
        assert_eq!(
            updated.version.version_start,
            Snapshot::working(1, 1).unwrap()
        );
        assert!(updated.version.version_start.is_working());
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
        // Seeded committed (band 0); the winning edit close+mints the working
        // successor working(1, 1) via the DL-71 first-edit leg (`apply` rejects a
        // true working seed).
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

        // The loser is a TYPED hard reject: bage's per-file lock rejects the
        // re-resolve (`RegionConflict`) after the winner rewrote the region, or
        // — if it slipped past the file leg — the graph-leg WORKING-BAND CAS
        // catches the winner's advanced seq (`WorkingAdvance`). Never a silent
        // success that interleaved.
        let loser = if ra.is_err() { ra } else { rb };
        let err = loser.unwrap_err();
        assert!(
            matches!(
                err,
                GddToolError::RegionConflict { .. } | GddToolError::WorkingAdvance { .. }
            ),
            "loser is a typed serialization reject, got {err}"
        );

        // The file is exactly ONE winner's text, never a corrupt splice.
        let live = std::fs::read_to_string(&path).unwrap();
        let landed_one =
            live.contains("func a() { return 1 }") ^ live.contains("func a() { return 2 }");
        assert!(landed_one, "file holds exactly one winner's bytes: {live}");

        // The graph advanced exactly one version — a single winning commit
        // close+minted the committed row's working successor working(1, 1).
        let updated = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(
            updated.version.version_start,
            Snapshot::working(1, 1).unwrap()
        );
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
        HyllaServer::new(binding, Arc::new(storage)).with_trust(temp_trust().await)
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
    /// node (kind classified from the path) in the same call — opened at the
    /// mid-session WORKING band `working(head_band, 1)` (DL-9/DL-11), so it is
    /// VISIBLE at HEAD yet is NOT a committed mint.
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
        // No artifact row exists → head_band 0, CLAMPED to band 1 (DL-70 r6) →
        // the create opens at the mid-session WORKING band `working(1, 1)`, NOT
        // a committed mint (DL-9/DL-11) and NOT band-0 legacy-committed content.
        assert_eq!(
            minted.version.version_start,
            Snapshot::working(1, 1).unwrap(),
            "fresh-corpus create opens at working(1, 1)"
        );
        assert!(
            minted.version.version_start.is_working(),
            "the create is a WORKING-band snapshot, never a committed mint"
        );
        assert!(minted.version.is_open(), "the created node is open at HEAD");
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

    /// A server whose artifact HEAD sits at `committed(1)` (an ingest ran), so
    /// `head_band == 1` — the common post-ingest state where `apply`'s V7
    /// committed-only guard TYPED-REJECTS a working-band mint. Whole-file
    /// create/move legs must route their working-band writes through
    /// `advance_working_set` (the `Open` op), never `apply`, to survive here.
    async fn server_after_ingest(binding: ScopeBinding) -> (HyllaServer, LibsqlStorage) {
        use hylla_storage::ArtifactMeta;
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .upsert_artifact(
                &artifact(),
                &ArtifactMeta {
                    display_name: "fixture".into(),
                    latest_version: Snapshot::committed(1).unwrap(),
                },
            )
            .await
            .expect("artifact HEAD at committed(1)");
        let server =
            HyllaServer::new(binding, Arc::new(storage.clone())).with_trust(temp_trust().await);
        (server, storage)
    }

    /// THE core fix: `create_file` AFTER an ingest (artifact head band 1) is NOT
    /// structurally rejected. The node OPENs at `working(1, 1)` — a working-band
    /// mint `apply`'s V7 guard would reject — via the `Open` op, and disk + graph
    /// stay consistent (bytes on disk, an open HEAD node pointing at them).
    #[tokio::test]
    async fn tools_gdd_create_file_after_ingest_opens_working_band_not_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.go");
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let (server, _storage) = server_after_ingest(ScopeBinding::unrestricted()).await;

        let out = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: path_str.clone(),
                    content: SRC.to_string(),
                },
            ))
            .await
            .expect("create-after-ingest must NOT be structurally rejected");

        assert_eq!(std::fs::read_to_string(&path).unwrap(), SRC, "bytes landed");
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();
        assert_eq!(out.node_id, id.to_string());
        let minted = server
            .storage()
            .get_node(&scope, &id)
            .await
            .expect("minted node open at HEAD");
        // Opens at working(head_band=1, 1) — the working-band mint apply() rejects.
        assert_eq!(
            minted.version.version_start,
            Snapshot::working(1, 1).unwrap(),
            "create-after-ingest opens working(1, 1)"
        );
        assert!(
            minted.version.version_start.is_working() && minted.version.is_open(),
            "an OPEN working-band node, never a committed mint"
        );
        assert_eq!(
            minted.core.locator.as_ref().unwrap().file_path.as_str(),
            path_str,
            "the minted node points at the created file"
        );
    }

    /// `move_file` AFTER an ingest: the source (an ingested committed node) is
    /// relocated and the DESTINATION OPENs at `working(1, 1)` in the current
    /// committed band via the `Open` op — the whole fold (source Close + dest
    /// Open) rides `advance_working_set`, never `apply`'s committed-only path.
    #[tokio::test]
    async fn tools_gdd_move_file_after_ingest_dest_opens_working_band() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("old.go");
        let to = dir.path().join("new.go");
        std::fs::write(&from, SRC).unwrap();
        let from_str = from.to_str().unwrap().to_string();
        let to_str = to.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let from_id = NodeIdBuilder::new(&artifact)
            .segment(from_str.as_str())
            .build();

        // Seed the source as a COMMITTED (ingested) file node at committed(1)
        // whose locator anchors SRC's real hashes (RAW_HASH), + head band 1.
        let (server, storage) = server_after_ingest(ScopeBinding::unrestricted()).await;
        let mut seeded = node(from_id.clone(), scope.clone(), &from_str, "code.File");
        seeded.version = SnapshotWindow::open(Snapshot::committed(1).unwrap());
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![seeded],
                edges: Vec::new(),
            })
            .await
            .expect("seed committed source node");

        let out = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::MoveFile {
                    from: from_str,
                    to: to_str.clone(),
                    expected_raw_hash: RAW_HASH.to_string(),
                },
            ))
            .await
            .expect("move-after-ingest must NOT be structurally rejected");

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
        let dest = server
            .storage()
            .get_node(&scope, &to_id)
            .await
            .expect("destination node open at HEAD");
        assert_eq!(
            dest.version.version_start,
            Snapshot::working(1, 1).unwrap(),
            "dest opens working(1, 1) in the committed head band"
        );
        assert!(dest.version.version_start.is_working() && dest.version.is_open());
        // Source window closed — invisible at HEAD.
        assert!(
            matches!(
                server.storage().get_node(&scope, &from_id).await,
                Err(StorageError::NodeNotFound { .. })
            ),
            "source node window closed"
        );
    }

    /// `create_file` then `edit_region` AFTER an ingest keeps the file in the
    /// WORKING band throughout: the create OPENs at `working(1, 1)`, the edit
    /// advances it IN PLACE to `working(1, 2)` — never a committed mint mid
    /// session (`hylla_gdd_commit` re-stamps the band later).
    #[tokio::test]
    async fn tools_gdd_create_then_edit_after_ingest_stays_in_working_band() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.go");
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let (server, _storage) = server_after_ingest(ScopeBinding::unrestricted()).await;
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();

        create(&server, &artifact, &path_str, SRC).await; // opens working(1, 1)
        let created = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(
            created.version.version_start,
            Snapshot::working(1, 1).unwrap(),
            "create opens working(1, 1) after ingest"
        );

        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "package main\n\nfunc a() { return }\n\nfunc b() {}\n".into(),
                },
            ))
            .await
            .expect("edit the created whole-file node");

        let edited = server.storage().get_node(&scope, &id).await.unwrap();
        assert!(
            edited.version.version_start.is_working(),
            "the file stays in the working band after the edit"
        );
        assert_eq!(
            edited.version.version_start,
            Snapshot::working(1, 2).unwrap(),
            "edit advances the created node IN PLACE to working(1, 2)"
        );
    }

    /// V7 divergence safety: a `create_file` whose graph identity ALREADY has an
    /// open row (a divergent state — an open node with no file on disk) is
    /// rejected BEFORE bage writes any bytes, so the reject leaves NO stranded
    /// disk bytes. The pre-check forecloses the F2 disk/graph divergence the old
    /// disk-first-then-`apply`-reject path created.
    #[tokio::test]
    async fn tools_gdd_create_over_open_identity_rejects_leaving_no_stranded_disk_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("live.go");
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();
        // A graph node is already OPEN at this identity, yet no file exists on
        // disk — the exact divergence a graph-write reject must not deepen.
        let existing = node(id.clone(), scope.clone(), &path_str, "code.File");
        let server = server_with(existing, scope.clone(), ScopeBinding::unrestricted()).await;
        assert!(!path.exists(), "precondition: no file on disk");

        let err = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: path_str.clone(),
                    content: SRC.to_string(),
                },
            ))
            .await
            .expect_err("create over an open identity must reject");
        assert!(matches!(err, GddToolError::Exists { .. }), "{err}");
        // No stranded disk bytes: the reject aborted before the disk mutation.
        assert!(!path.exists(), "no file written before the graph reject");
        // The pre-existing node is byte-intact.
        let unchanged = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(unchanged.version.version_start, Snapshot::new(1));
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

    /// THE G-sweep fix: `delete_file` AFTER an ingest of a node CREATED THIS
    /// SESSION (open row at `working(1, 1)`, the class `apply`'s V7 committed-only
    /// guard REJECTS) closes cleanly via the working-band `Close` fold — the file
    /// is unlinked and the node's window closes at `working(1, 2)` with no
    /// successor row. Before the fix this delete drove `apply`, which typed-
    /// rejected the working-band close AFTER the disk unlink → file gone, node
    /// left open at HEAD (F2 disk/graph divergence).
    #[tokio::test]
    async fn tools_gdd_delete_after_ingest_of_created_node_closes_via_working_band() {
        use futures::StreamExt as _;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.go");
        let path_str = path.to_str().unwrap().to_string();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();
        let (server, _storage) = server_after_ingest(ScopeBinding::unrestricted()).await;

        create(&server, &artifact, &path_str, SRC).await; // opens working(1, 1)
        assert_eq!(
            server
                .storage()
                .get_node(&scope, &id)
                .await
                .unwrap()
                .version
                .version_start,
            Snapshot::working(1, 1).unwrap(),
            "created-after-ingest node opens working(1, 1)"
        );

        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::DeleteFile {
                    path: path_str.clone(),
                    expected_raw_hash: RAW_HASH.to_string(),
                },
            ))
            .await
            .expect("delete of a created-this-session working-band node must close cleanly");

        assert!(!path.exists(), "file unlinked on graph success");
        assert!(
            matches!(
                server.storage().get_node(&scope, &id).await,
                Err(StorageError::NodeNotFound { .. })
            ),
            "node gone at HEAD"
        );
        // Closed at working(1, 2) — resolvable at its create as_of working(1, 1).
        let at: Vec<Node> = server
            .storage()
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::at(Snapshot::working(1, 1).unwrap())),
                ..Default::default()
            })
            .map(|r| r.expect("row"))
            .collect()
            .await;
        let closed = at
            .iter()
            .find(|n| n.core.id == id)
            .expect("deleted created node still resolvable at its create as_of");
        assert_eq!(
            closed.version.version_end,
            Some(Snapshot::working(1, 2).unwrap()),
            "window closed at working(1, 2), no successor row (DL-11)"
        );
    }

    /// The falsifier's create→edit→delete-after-ingest e2e: EVERY leg stays in
    /// the WORKING band and NONE is rejected by `apply`'s V7 committed-only guard.
    /// create opens `working(1, 1)`; edit advances it IN PLACE to `working(1, 2)`;
    /// delete closes that working row at `working(1, 3)` (file unlinked). The
    /// whole chain lives in the working band until `hylla_gdd_commit` re-stamps it.
    #[tokio::test]
    async fn tools_gdd_create_edit_delete_after_ingest_all_working_band() {
        use futures::StreamExt as _;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.go");
        let path_str = path.to_str().unwrap().to_string();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();
        let (server, _storage) = server_after_ingest(ScopeBinding::unrestricted()).await;

        create(&server, &artifact, &path_str, SRC).await; // working(1, 1)
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "package main\n\nfunc a() { return }\n\nfunc b() {}\n".into(),
                },
            ))
            .await
            .expect("edit the created node after ingest, working band");

        let edited = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(
            edited.version.version_start,
            Snapshot::working(1, 2).unwrap(),
            "edit advances the created node IN PLACE to working(1, 2)"
        );
        // Delete drift-gates on the CURRENT live hash the edit rewrote.
        let raw = edited
            .core
            .locator
            .as_ref()
            .unwrap()
            .file_raw_hash
            .as_str()
            .to_string();

        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::DeleteFile {
                    path: path_str.clone(),
                    expected_raw_hash: raw,
                },
            ))
            .await
            .expect("delete after edit, working band, NO apply-guard reject");

        assert!(!path.exists(), "file unlinked");
        assert!(
            matches!(
                server.storage().get_node(&scope, &id).await,
                Err(StorageError::NodeNotFound { .. })
            ),
            "node gone at HEAD after the working-band delete"
        );
        // Closed at working(1, 3), resolvable at its post-edit as_of working(1, 2).
        let at: Vec<Node> = server
            .storage()
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::at(Snapshot::working(1, 2).unwrap())),
                ..Default::default()
            })
            .map(|r| r.expect("row"))
            .collect()
            .await;
        let closed = at
            .iter()
            .find(|n| n.core.id == id)
            .expect("deleted node resolvable at its post-edit as_of");
        assert_eq!(
            closed.version.version_end,
            Some(Snapshot::working(1, 3).unwrap()),
            "edited-then-deleted node closes at working(1, 3)"
        );
    }

    /// Full mid-session lifecycle AFTER an ingest — create→edit→delete then a
    /// fresh create→move — every leg a WORKING-band write through the primitive,
    /// none rejected by `apply`'s V7 guard. Proves the whole GDD file-op surface
    /// (not just delete) is guard-safe once the artifact has committed history.
    #[tokio::test]
    async fn tools_gdd_full_session_create_edit_delete_move_after_ingest_no_apply_reject() {
        let dir = tempfile::tempdir().unwrap();
        let f1 = dir.path().join("f1.go");
        let f2 = dir.path().join("f2.go");
        let f3 = dir.path().join("f3.go");
        let f1_str = f1.to_str().unwrap().to_string();
        let f2_str = f2.to_str().unwrap().to_string();
        let f3_str = f3.to_str().unwrap().to_string();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let (server, _storage) = server_after_ingest(ScopeBinding::unrestricted()).await;

        let f1_id = NodeIdBuilder::new(&artifact)
            .segment(f1_str.as_str())
            .build();
        let f3_id = NodeIdBuilder::new(&artifact)
            .segment(f3_str.as_str())
            .build();

        // create f1 → working(1, 1); edit f1 → working(1, 2); delete f1.
        create(&server, &artifact, &f1_str, SRC).await;
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: f1_id.to_string(),
                    new_text: "package main\n\nfunc a() { return }\n\nfunc b() {}\n".into(),
                },
            ))
            .await
            .expect("edit f1");
        let raw_f1 = server
            .storage()
            .get_node(&scope, &f1_id)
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
                    path: f1_str.clone(),
                    expected_raw_hash: raw_f1,
                },
            ))
            .await
            .expect("delete f1 (working band)");
        assert!(!f1.exists());
        assert!(matches!(
            server.storage().get_node(&scope, &f1_id).await,
            Err(StorageError::NodeNotFound { .. })
        ));

        // create f2 → working(1, 1); move f2 → f3 (dest opens working(1, 2)).
        create(&server, &artifact, &f2_str, SRC).await;
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::MoveFile {
                    from: f2_str.clone(),
                    to: f3_str.clone(),
                    expected_raw_hash: RAW_HASH.to_string(),
                },
            ))
            .await
            .expect("move f2 → f3 (working band)");

        assert!(!f2.exists(), "move source unlinked");
        assert_eq!(
            std::fs::read_to_string(&f3).unwrap(),
            SRC,
            "bytes relocated"
        );
        let dest = server.storage().get_node(&scope, &f3_id).await.unwrap();
        assert_eq!(
            dest.version.version_start,
            Snapshot::working(1, 2).unwrap(),
            "move destination opens working(1, 2) in the committed head band"
        );
        assert!(dest.version.version_start.is_working() && dest.version.is_open());
    }

    /// Divergence invariant under a delete racing a same-file edit: whatever the
    /// outcome, the file's on-disk presence EQUALS the node's open-at-HEAD state —
    /// never a stranded unlink with an orphaned open node, and never a closed node
    /// with the bytes still on disk. The graph close runs BEFORE the disk unlink,
    /// so a rejected delete graph-write (the edit won the working-band CAS, or the
    /// edit changed the bytes so the drift gate rejects) leaves the file PRESENT
    /// and the node OPEN; a winning delete closes the node THEN unlinks. The
    /// invariant holds regardless of which leg wins, so the assertion is
    /// race-outcome-independent.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn tools_gdd_delete_racing_edit_never_diverges() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        let path_str = path.to_str().unwrap().to_string();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();
        let server = empty_server(ScopeBinding::unrestricted()).await;

        create(&server, &artifact, &path_str, SRC).await; // node open working(0, 1)

        let del = {
            let server = server.clone();
            let artifact = artifact.clone();
            let path_str = path_str.clone();
            tokio::spawn(async move {
                server
                    .run_graph_edit(params(
                        &artifact,
                        GraphEditLeg::DeleteFile {
                            path: path_str,
                            expected_raw_hash: RAW_HASH.to_string(),
                        },
                    ))
                    .await
            })
        };
        let edt = {
            let server = server.clone();
            let artifact = artifact.clone();
            let id = id.clone();
            tokio::spawn(async move {
                server
                    .run_graph_edit(params(
                        &artifact,
                        GraphEditLeg::EditRegion {
                            node_id: id.to_string(),
                            new_text: "package main\n\nfunc a() { _ = 1 }\n\nfunc b() {}\n".into(),
                        },
                    ))
                    .await
            })
        };
        let (_d, _e) = tokio::join!(del, edt);

        // The anti-divergence invariant: bytes-present iff node-open. No stranded
        // state on either the winning or the rejected path.
        let file_present = path.exists();
        let node_open = server.storage().get_node(&scope, &id).await.is_ok();
        assert_eq!(
            file_present, node_open,
            "delete/edit race left divergence: file_present={file_present} node_open={node_open}"
        );
    }

    /// `delete_file` with the matching raw_hash unlinks the file AND closes its
    /// graph node's version window at a WORKING snapshot with NO successor row
    /// (DL-11): the deletion is VISIBLE at HEAD (no open HEAD row survives) yet
    /// the node stays readable at the prior COMMITTED `as_of` it was ingested
    /// at — a mid-session working deletion, NEVER a committed mint.
    ///
    /// Seeds a COMMITTED (ingested) node at `committed(1)` — bytes on disk hash
    /// to [`RAW_HASH`], the drift gate's expected value — so the close is
    /// forward off a real committed row, the case the working-band ruling
    /// targets (a created-then-deleted working node never had a committed span).
    #[tokio::test]
    async fn tools_gdd_delete_file_unlinks_and_closes_the_node_window() {
        use futures::StreamExt as _;
        use hylla_storage::ArtifactMeta;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();

        // Seed as a committed(1) ingested node + artifact HEAD at committed(1),
        // so head_band == 1 and the delete closes forward at working(1, 1).
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let mut seeded = node(id.clone(), scope.clone(), &path_str, "code.File");
        seeded.version = SnapshotWindow::open(Snapshot::committed(1).unwrap());
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![seeded],
                edges: Vec::new(),
            })
            .await
            .expect("seed committed node");
        storage
            .upsert_artifact(
                &artifact,
                &ArtifactMeta {
                    display_name: "fixture".into(),
                    latest_version: Snapshot::committed(1).unwrap(),
                },
            )
            .await
            .expect("artifact HEAD at committed(1)");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(temp_trust().await);

        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::DeleteFile {
                    path: path_str.clone(),
                    expected_raw_hash: RAW_HASH.to_string(),
                },
            ))
            .await
            .expect("delete leg");

        assert!(!path.exists(), "the file was unlinked");
        // Gone at HEAD: the closed working window leaves no open HEAD row.
        assert!(
            matches!(
                server.storage().get_node(&scope, &id).await,
                Err(StorageError::NodeNotFound { .. })
            ),
            "the file node's window is closed — no open HEAD row (DL-11)"
        );
        // Still present at the prior committed as_of: the window closed at
        // working(1, 1) so it still CONTAINS committed(1).
        let as_of: Vec<Node> = server
            .storage()
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::at(Snapshot::committed(1).unwrap())),
                ..Default::default()
            })
            .map(|r| r.expect("row"))
            .collect()
            .await;
        let historical = as_of
            .iter()
            .find(|n| n.core.id == id)
            .expect("deleted node still visible at prior committed as_of");
        assert_eq!(
            historical.version.version_start,
            Snapshot::committed(1).unwrap()
        );
        assert_eq!(
            historical.version.version_end,
            Some(Snapshot::working(1, 1).unwrap()),
            "window closed at the WORKING band with no successor row (DL-11)"
        );
    }

    /// `move_file` relocates the bytes unchanged AND reflects the move in the
    /// graph in the same call: the source node's window CLOSES at a WORKING
    /// snapshot and a fresh whole-file node OPENS at the destination at that
    /// SAME working snapshot (DL-9) — a mid-session relocate, never a committed
    /// mint. Source created at `working(1, 1)`, so the move lands at
    /// `working(1, 2)`.
    #[tokio::test]
    async fn tools_gdd_move_file_relocates_bytes_and_reflects_in_graph() {
        use futures::StreamExt as _;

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
            "source node window closed — no open HEAD row"
        );
        let dest = server
            .storage()
            .get_node(&scope, &to_id)
            .await
            .expect("destination node opened");
        assert_eq!(dest.core.locator.unwrap().file_path.as_str(), to_str);
        // Old id CLOSED working, new id OPEN working — one shared working
        // snapshot working(1, 2) (source created at working(1, 1)), never a
        // committed mint (DL-9).
        assert_eq!(
            dest.version.version_start,
            Snapshot::working(1, 2).unwrap(),
            "destination opens at the shared working snapshot"
        );
        assert!(
            dest.version.version_start.is_working() && dest.version.is_open(),
            "destination is an OPEN working-band node"
        );
        // The source's closed window still resolves at its working as_of, ending
        // exactly at the shared move snapshot.
        let as_of: Vec<Node> = server
            .storage()
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::at(Snapshot::working(1, 1).unwrap())),
                ..Default::default()
            })
            .map(|r| r.expect("row"))
            .collect()
            .await;
        let closed_src = as_of
            .iter()
            .find(|n| n.core.id == from_id)
            .expect("source visible at its working as_of");
        assert_eq!(
            closed_src.version.version_end,
            Some(Snapshot::working(1, 2).unwrap()),
            "source closed at the shared working snapshot"
        );
    }

    /// Committed-HEAD-axis invariant (V2b-2, supersedes the G3-R3 "past the
    /// artifact HEAD" mint): `edit_region` never consults the committed ARTIFACT
    /// HEAD. The new working snapshot's band comes from the EDITED ROW's own band
    /// (clamped `>= 1`, DL-71 `derive_new_snapshot`), NOT the artifact head — so a
    /// committed row seeded at `working(0, 10)` (a legacy band-0 committed value,
    /// seq irrelevant) first-edits to `working(1, 1)`, band 1, regardless of the
    /// committed HEAD sitting at `committed(11)` on the orthogonal band axis. The
    /// old forward-only-past-HEAD mint is dead: working seqs live BELOW committed
    /// band+1 by construction, so a later ingest run's `as_of` is never leaked
    /// into.
    #[tokio::test]
    async fn tools_gdd_edit_region_advances_working_band_ignoring_committed_head() {
        use hylla_storage::ArtifactMeta;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        // Committed row seeded at working(0, 10) (legacy band-0 committed value 10
        // — `apply` accepts it; the single-source predicate reads it as committed).
        // A later committed HEAD sits at committed(11) on the ORTHOGONAL band axis
        // — it must NOT be consulted for the working successor's band.
        let mut n = node(id.clone(), scope.clone(), &path_str, "code.Function");
        n.version = SnapshotWindow::open(Snapshot::working(0, 10).unwrap());
        let server = server_with(n, scope.clone(), ScopeBinding::unrestricted()).await;
        server
            .storage()
            .upsert_artifact(
                &artifact,
                &ArtifactMeta {
                    display_name: "fixture".into(),
                    latest_version: Snapshot::committed(11).unwrap(),
                },
            )
            .await
            .expect("committed HEAD at band 11");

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
            Snapshot::working(1, 1).unwrap(),
            "first-edit successor in the row's OWN band (0 -> clamp 1), committed HEAD ignored"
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
                veracity: None,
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
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(temp_trust().await);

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

    /// DL-5(c) at the tool level: THREE sequential `edit_region` calls on the
    /// SAME region. The seeded committed row (band 0) close+mints its working
    /// successor working(1,1) on the FIRST edit (DL-71 first-edit leg), then the
    /// two later edits advance that OPEN working row IN PLACE working(1,1)→(1,2)→
    /// (1,3). The open-row count stays 1 throughout; the later edits mint NO
    /// history — an `as_of` read at each in-place-passed working seq ((1,1),(1,2))
    /// finds the node ABSENT, proving those advances never closed+inserted.
    #[tokio::test]
    async fn tools_gdd_three_sequential_edits_advance_in_place_row_count_one() {
        use futures::StreamExt as _;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        // Seeded committed (band-0 `Snapshot::new(1)`); `apply` rejects a true
        // working seed, so the row starts committed and the first edit close+mints
        // its working successor working(1, 1) (DL-71 first-edit leg).
        let n = node(id.clone(), scope.clone(), &path_str, "code.Function");
        let server = server_with(n, scope.clone(), ScopeBinding::unrestricted()).await;

        for (i, text) in [
            "func a() { return 1 }",
            "func a() { return 2 }",
            "func a() { return 3 }",
        ]
        .into_iter()
        .enumerate()
        {
            server
                .run_graph_edit(params(
                    &artifact,
                    GraphEditLeg::EditRegion {
                        node_id: id.to_string(),
                        new_text: text.into(),
                    },
                ))
                .await
                .expect("edit lands");

            let updated = server.storage().get_node(&scope, &id).await.unwrap();
            // Edit 0 (i=0) first-edits committed -> working(1,1); edits 1,2 advance
            // that working row in place -> working(1,2), working(1,3).
            assert_eq!(
                updated.version.version_start,
                Snapshot::working(1, i as i64 + 1).unwrap(),
                "first edit close+mints working(1,1); later edits advance in place"
            );
            // Exactly ONE open row for the file — no per-edit history growth.
            let open: Vec<Node> = server
                .storage()
                .nodes(NodeQuery {
                    scope: Some(scope.clone()),
                    file_path: Some(Utf8PathBuf::from(path_str.clone())),
                    ..Default::default()
                })
                .map(|r| r.expect("row"))
                .collect()
                .await;
            assert_eq!(open.len(), 1, "row count stays 1 across edits");
        }

        // Each working seq the OPEN row passed THROUGH in place ((1,1),(1,2) — it
        // now sits at (1,3)) left NO persisted row: had an in-place edit instead
        // done a close+insert, an `as_of` at that seq would resolve the node.
        for seq in 1..=2 {
            let at: Vec<Node> = server
                .storage()
                .nodes(NodeQuery {
                    scope: Some(scope.clone()),
                    snapshot: Some(SnapshotPredicate::at(Snapshot::working(1, seq).unwrap())),
                    ..Default::default()
                })
                .map(|r| r.expect("row"))
                .collect()
                .await;
            assert!(
                at.iter().all(|node| node.core.id != id),
                "no history row persisted at working(1, {seq}) — in-place UPDATE"
            );
        }
    }

    /// A file of FIVE committed sibling decls edited 3× keeps each sibling at ONE
    /// open row — the "one open row per identity" invariant is band-wide, not just
    /// the edited node (DL-5(c)). Editing `a` shifts `b`..`e` each time; on the
    /// FIRST edit every sibling first-edits its committed row to working(1,1)
    /// (DL-71), then the two later edits advance each in place, so after three
    /// edits every node sits at a single open working row at working(1, 3), five
    /// open rows total.
    #[tokio::test]
    async fn tools_gdd_editing_one_of_five_siblings_thrice_keeps_each_at_one_row() {
        use futures::StreamExt as _;

        const SRC5: &str = "package main\n\nfunc a() {}\n\nfunc b() {}\n\nfunc c() {}\n\nfunc d() {}\n\nfunc e() {}\n";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC5).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        // Mint one node per parsed function decl — real bage blocks/locators.
        let parsed = hylla_ingest::FileParser::new()
            .parse_file(camino::Utf8Path::new(&path_str))
            .expect("parse fixture");
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let funcs: Vec<(NodeId, &hylla_ingest::ParsedBlock)> = parsed
            .blocks
            .iter()
            .filter(|b| b.kind == "function_declaration")
            .map(|b| {
                (
                    NodeIdBuilder::new(&artifact)
                        .segment(format!("main.go/{}", b.name))
                        .build(),
                    b,
                )
            })
            .collect();
        assert_eq!(funcs.len(), 5, "five sibling decls seeded");
        let a_id = funcs
            .iter()
            .find(|(_, b)| b.name == "a")
            .map(|(id, _)| id.clone())
            .expect("func a");

        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let seed: Vec<ModelNode> = funcs
            .iter()
            .map(|(id, b)| ModelNode {
                core: NodeCore {
                    id: id.clone(),
                    scope: scope.clone(),
                    kind: format!("code.{}", b.kind).into(),
                    name: b.name.as_str().into(),
                    locator: Some(b.locator.clone()),
                    content: None,
                    veracity: None,
                },
                // Committed seed (band-0 legacy value 1 == `Snapshot::new(1)`);
                // `apply` accepts it, and the first edit close+mints working(1,1).
                version: SnapshotWindow::open(Snapshot::working(0, 1).unwrap()),
                enrichment: None,
            })
            .collect();
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: seed,
                edges: Vec::new(),
            })
            .await
            .expect("seed five siblings");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(temp_trust().await);

        for text in ["func a() { return 1 }", "func a() { _ = 2 }", "func a() {}"] {
            server
                .run_graph_edit(params(
                    &artifact,
                    GraphEditLeg::EditRegion {
                        node_id: a_id.to_string(),
                        new_text: text.into(),
                    },
                ))
                .await
                .expect("edit lands");
        }

        // Every sibling ends at a SINGLE open working row at working(1, 3) (a
        // first-edit to working(1,1) + two in-place advances); five open rows total.
        let open: Vec<Node> = server
            .storage()
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                file_path: Some(Utf8PathBuf::from(path_str.clone())),
                ..Default::default()
            })
            .map(|r| r.expect("row"))
            .collect()
            .await;
        assert_eq!(
            open.len(),
            5,
            "one open row per sibling — no history growth"
        );
        for (id, _) in &funcs {
            let n = server.storage().get_node(&scope, id).await.unwrap();
            assert_eq!(
                n.version.version_start,
                Snapshot::working(1, 3).unwrap(),
                "sibling {id} first-edited then advanced in place to working(1, 3)"
            );
        }
    }

    /// Edit + contained-child delete in ONE intersection fold, applied
    /// ATOMICALLY (DL-11): emptying `impl S {}` deletes method `m`, so `m`'s
    /// window CLOSES at the working band (invisible at HEAD, still resolvable at
    /// its prior `as_of`) while the enclosing `impl` advances IN PLACE — both in
    /// one `advance_working_set` transaction, so either both land or neither.
    #[tokio::test]
    async fn tools_gdd_edit_deleting_a_child_closes_it_at_working_atomically() {
        use futures::StreamExt as _;

        const RS_SRC: &str =
            "struct S;\n\nimpl S {\n    fn m(&self) -> i32 {\n        1\n    }\n}\n";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lib.rs");
        std::fs::write(&path, RS_SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();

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
                name: block.name.as_str().into(),
                locator: Some(block.locator.clone()),
                content: None,
                veracity: None,
            },
            // Committed seed (band-0 legacy value 1 == `Snapshot::new(1)`); `apply`
            // accepts it. The fold first-edits the impl to working(1,1) and closes
            // the deleted child at that same working snapshot.
            version: SnapshotWindow::open(Snapshot::working(0, 1).unwrap()),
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
            .expect("seed impl + method");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(temp_trust().await);

        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: impl_id.to_string(),
                    new_text: "impl S {}".into(),
                },
            ))
            .await
            .expect("edit+delete fold lands");

        // The enclosing impl first-edited its committed row (open, working(1, 1)).
        let impl_after = server.storage().get_node(&scope, &impl_id).await.unwrap();
        assert_eq!(
            impl_after.version.version_start,
            Snapshot::working(1, 1).unwrap(),
            "impl first-edited to the working band"
        );

        // The contained method is CLOSED — invisible at HEAD (no open row).
        assert!(
            matches!(
                server.storage().get_node(&scope, &m_id).await,
                Err(StorageError::NodeNotFound { .. })
            ),
            "deleted child has no open HEAD row"
        );

        // ...yet still resolvable at its pre-edit working `as_of`, its window
        // closed exactly at the working snapshot the fold advanced to (DL-11).
        let as_of: Vec<Node> = server
            .storage()
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::at(Snapshot::working(0, 1).unwrap())),
                ..Default::default()
            })
            .map(|r| r.expect("row"))
            .collect()
            .await;
        let closed_m = as_of
            .iter()
            .find(|n| n.core.id == m_id)
            .expect("deleted child visible at prior working as_of");
        assert_eq!(
            closed_m.version.version_end,
            Some(Snapshot::working(1, 1).unwrap()),
            "child window closed at the working band, no successor row (DL-11)"
        );
    }

    /// The V2b-F1 core invariant: no working `as_of` in band 0 resolves more
    /// than ONE row for `id` under `path`. Scans every working seq `1..=max_seq`
    /// and counts the identity's rows a time-travel read surfaces — the direct
    /// encoding of "no two overlapping windows".
    async fn assert_no_overlap_for(
        server: &HyllaServer,
        scope: &Scope,
        id: &NodeId,
        path: &str,
        max_seq: i64,
    ) {
        for seq in 1..=max_seq {
            let rows: Vec<Node> = server
                .storage()
                .nodes(NodeQuery {
                    scope: Some(scope.clone()),
                    file_path: Some(Utf8PathBuf::from(path)),
                    snapshot: Some(SnapshotPredicate::at(Snapshot::working(0, seq).unwrap())),
                    ..Default::default()
                })
                .map(|r| r.expect("row"))
                .collect()
                .await;
            let n = rows.iter().filter(|n| &n.core.id == id).count();
            assert!(
                n <= 1,
                "V2b-F1: {n} rows of {id} resolvable at one working as_of working(0, {seq})"
            );
        }
    }

    /// V2b-F1 overlap case: a legal create→edit→delete→create on ONE path never
    /// leaves two rows resolvable at a single working `as_of`. The edit bumps
    /// the working seq (working(0,1)→working(0,2)) so the delete closes ABOVE
    /// the create (at working(0,3)); the recreate consults that CLOSED delete
    /// row — not just the absent OPEN row `apply()`'s upsert guard sees — and
    /// opens strictly above it at working(0,4). BEFORE the fix the recreate
    /// minted a fixed working(0,1), whose open window straddled the closed
    /// [w2,w3) delete row → two rows at as_of working(0,2).
    #[tokio::test]
    async fn tools_gdd_create_edit_delete_recreate_never_overlaps_windows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        let path_str = path.to_str().unwrap().to_string();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();
        let server = empty_server(ScopeBinding::unrestricted()).await;

        create(&server, &artifact, &path_str, SRC).await; // opens working(1, 1)
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "package main\n\nfunc a() { return }\n\nfunc b() {}\n".into(),
                },
            ))
            .await
            .expect("edit leg"); // advances IN PLACE to working(1, 2)

        // The delete drift gate needs the CURRENT live raw hash — read it off
        // the node's own locator, which the edit rewrote to the new file hash.
        let after_edit = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(
            after_edit.version.version_start,
            Snapshot::working(1, 2).unwrap(),
            "edit advanced the working seq in place"
        );
        let raw = after_edit
            .core
            .locator
            .as_ref()
            .unwrap()
            .file_raw_hash
            .as_str()
            .to_string();

        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::DeleteFile {
                    path: path_str.clone(),
                    expected_raw_hash: raw,
                },
            ))
            .await
            .expect("delete leg"); // closes working(1,2) at working(1, 3)

        create(&server, &artifact, &path_str, SRC).await; // reopens above closed

        let reopened = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(
            reopened.version.version_start,
            Snapshot::working(1, 4).unwrap(),
            "recreate opens strictly above the closed delete row (working(1,3))"
        );
        assert_no_overlap_for(&server, &scope, &id, &path_str, 5).await;
    }

    /// V2b-F1 resurrection case: create→delete→create at an IDENTICAL path does
    /// NOT flip the closed delete row back open through the
    /// `ON CONFLICT(...,version_start) DO UPDATE` upsert. Consulting the closed
    /// row's consumed seq, the recreate lands at a DISTINCT, higher
    /// version_start (working(1,3)); the delete row stays closed at [w1,w2).
    /// BEFORE the fix the recreate reused version_start working(1,1), the exact
    /// key the closed row occupies, and the upsert cleared its `version_end`.
    #[tokio::test]
    async fn tools_gdd_create_delete_recreate_does_not_resurrect_the_closed_row() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        let path_str = path.to_str().unwrap().to_string();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();
        let server = empty_server(ScopeBinding::unrestricted()).await;

        create(&server, &artifact, &path_str, SRC).await; // opens working(1, 1)
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::DeleteFile {
                    path: path_str.clone(),
                    expected_raw_hash: RAW_HASH.to_string(),
                },
            ))
            .await
            .expect("delete leg"); // closes working(1,1) at working(1, 2)
        create(&server, &artifact, &path_str, SRC).await; // reopens working(1, 3)

        let reopened = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(
            reopened.version.version_start,
            Snapshot::working(1, 3).unwrap(),
            "recreate lands at a fresh version_start, never reusing the closed key"
        );

        // The closed delete row still resolves at its prior working as_of and is
        // STILL closed — never resurrected to an open HEAD row by the upsert.
        let at1: Vec<Node> = server
            .storage()
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                file_path: Some(Utf8PathBuf::from(path_str.clone())),
                snapshot: Some(SnapshotPredicate::at(Snapshot::working(1, 1).unwrap())),
                ..Default::default()
            })
            .map(|r| r.expect("row"))
            .collect()
            .await;
        let closed = at1
            .iter()
            .find(|n| n.core.id == id)
            .expect("closed delete row still resolvable at working(1,1)");
        assert_eq!(
            closed.version.version_start,
            Snapshot::working(1, 1).unwrap()
        );
        assert_eq!(
            closed.version.version_end,
            Some(Snapshot::working(1, 2).unwrap()),
            "delete row stays closed — the ON CONFLICT upsert never reopened it"
        );
        assert_no_overlap_for(&server, &scope, &id, &path_str, 3).await;
    }

    /// V2b-F1 move-dest case: moving a file INTO a previously-deleted path opens
    /// the destination node ABOVE its OWN closed history. The dest path lives
    /// (create working(1,1)) then dies (delete closes at working(1,2)); a later
    /// move onto it must clear that closed [w1,w2) row, opening the dest at
    /// working(1,3) — never a fixed seq that would overlap the closed row.
    #[tokio::test]
    async fn tools_gdd_move_into_previously_deleted_path_opens_above_closed_history() {
        let dir = tempfile::tempdir().unwrap();
        let dst = dir.path().join("dst.go");
        let src = dir.path().join("src.go");
        let dst_str = dst.to_str().unwrap().to_string();
        let src_str = src.to_str().unwrap().to_string();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let dst_id = NodeIdBuilder::new(&artifact)
            .segment(dst_str.as_str())
            .build();
        let server = empty_server(ScopeBinding::unrestricted()).await;

        // Dst path lives then dies — leaves a CLOSED row at dst_id.
        create(&server, &artifact, &dst_str, SRC).await; // dst working(1, 1)
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::DeleteFile {
                    path: dst_str.clone(),
                    expected_raw_hash: RAW_HASH.to_string(),
                },
            ))
            .await
            .expect("delete dst"); // dst closed [w1, w2)

        // A fresh source, then move it ONTO the dead dst path.
        create(&server, &artifact, &src_str, SRC).await; // src working(1, 1)
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::MoveFile {
                    from: src_str.clone(),
                    to: dst_str.clone(),
                    expected_raw_hash: RAW_HASH.to_string(),
                },
            ))
            .await
            .expect("move leg");

        let reopened = server.storage().get_node(&scope, &dst_id).await.unwrap();
        assert_eq!(
            reopened.version.version_start,
            Snapshot::working(1, 3).unwrap(),
            "dest opens above its own closed delete row (working(1,2)), not at seq 1"
        );
        assert_no_overlap_for(&server, &scope, &dst_id, &dst_str, 4).await;
    }

    // ---- T2 trust gate (DL-1/DL-10/DL-12) ----

    /// The load-bearing refusal: with a trust gate that trusts NOTHING (empty
    /// table → `Unknown`), EVERY gdd leg — edit_region, create_file,
    /// delete_file, move_file — refuses with the typed
    /// `McpError::UntrustedRepo{decision: Unknown}` and writes NOTHING to disk.
    /// A headless agent cannot self-grant, so `Unknown` is a hard refuse.
    #[tokio::test]
    async fn tools_gdd_untrusted_repo_refuses_every_leg_and_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let existing = dir.path().join("main.go");
        std::fs::write(&existing, SRC).unwrap();
        let existing_str = existing.to_str().unwrap().to_string();
        let new_path = dir.path().join("new.go");
        let new_str = new_path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        let n = node(id.clone(), scope.clone(), &existing_str, "code.Function");

        // Storage seeded so edit_region can RESOLVE the node (a storage read is
        // fine); the trust gate over an empty table refuses before any fs write.
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![n],
                edges: Vec::new(),
            })
            .await
            .expect("apply");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(empty_trust().await);

        // edit_region — file bytes untouched.
        let err = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return }".into(),
                },
            ))
            .await
            .expect_err("edit_region on untrusted repo must refuse");
        assert!(
            matches!(
                err,
                GddToolError::Scope(McpError::UntrustedRepo {
                    decision: TrustDecision::Unknown,
                    ..
                })
            ),
            "{err}"
        );
        assert_eq!(
            std::fs::read_to_string(&existing).unwrap(),
            SRC,
            "edit_region wrote nothing"
        );

        // create_file — nothing created.
        let err = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: new_str.clone(),
                    content: SRC.into(),
                },
            ))
            .await
            .expect_err("create_file on untrusted repo must refuse");
        assert!(
            matches!(err, GddToolError::Scope(McpError::UntrustedRepo { .. })),
            "{err}"
        );
        assert!(!new_path.exists(), "create_file wrote nothing");

        // delete_file — nothing unlinked.
        let err = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::DeleteFile {
                    path: existing_str.clone(),
                    expected_raw_hash: RAW_HASH.into(),
                },
            ))
            .await
            .expect_err("delete_file on untrusted repo must refuse");
        assert!(
            matches!(err, GddToolError::Scope(McpError::UntrustedRepo { .. })),
            "{err}"
        );
        assert!(existing.exists(), "delete_file unlinked nothing");

        // move_file — nothing relocated.
        let err = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::MoveFile {
                    from: existing_str.clone(),
                    to: new_str.clone(),
                    expected_raw_hash: RAW_HASH.into(),
                },
            ))
            .await
            .expect_err("move_file on untrusted repo must refuse");
        assert!(
            matches!(err, GddToolError::Scope(McpError::UntrustedRepo { .. })),
            "{err}"
        );
        assert!(
            existing.exists() && !new_path.exists(),
            "move_file relocated nothing"
        );
    }

    /// A DEEPER `Denied` decision (not merely absent) also refuses, carrying
    /// `decision: Denied` — a carved-out untrusted hole is honored even if a
    /// shallower trust exists (deepest-ancestor-wins from T1).
    #[tokio::test]
    async fn tools_gdd_denied_repo_refuses_with_denied_decision() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.go");
        let path_str = path.to_str().unwrap().to_string();
        let artifact = artifact();

        let canon = std::fs::canonicalize(dir.path()).unwrap();
        let db = SettingsDb::open_in_memory().await.unwrap();
        db.trust_set(
            Utf8PathBuf::from_path_buf(canon).unwrap(),
            TrustKind::Dir,
            TrustDecision::Denied,
        )
        .await
        .unwrap();

        let storage = LibsqlStorage::open_in_memory().await.unwrap();
        storage.ensure_schema().await.unwrap();
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(TrustGate::new(db));

        let err = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: path_str,
                    content: SRC.into(),
                },
            ))
            .await
            .expect_err("create on a denied repo must refuse");
        assert!(
            matches!(
                err,
                GddToolError::Scope(McpError::UntrustedRepo {
                    decision: TrustDecision::Denied,
                    ..
                })
            ),
            "{err}"
        );
        assert!(!path.exists(), "denied create wrote nothing");
    }

    /// DL-12: the gate CANONICALIZES before the (lexical) trust check. Only the
    /// REAL canonical repo root is trusted; the leg is driven through a SYMLINK
    /// path that is NOT lexically under the trusted root. Canonicalization
    /// resolves the symlink FIRST, so the create resolves `Trusted` and lands —
    /// proving the symlink-escape is closed (had the raw lexical path been
    /// checked, it would have been `Unknown` and refused).
    #[tokio::test]
    async fn tools_gdd_trust_gate_canonicalizes_symlinked_repo_root_before_check() {
        let real = tempfile::tempdir().unwrap();
        let link_parent = tempfile::tempdir().unwrap();
        let link = link_parent.path().join("link");
        std::os::unix::fs::symlink(real.path(), &link).unwrap();

        // Trust ONLY the real canonical root — never the symlink path.
        let canon_real = std::fs::canonicalize(real.path()).unwrap();
        let db = SettingsDb::open_in_memory().await.unwrap();
        db.trust_set(
            Utf8PathBuf::from_path_buf(canon_real).unwrap(),
            TrustKind::Dir,
            TrustDecision::Trusted,
        )
        .await
        .unwrap();

        let artifact = artifact();
        let storage = LibsqlStorage::open_in_memory().await.unwrap();
        storage.ensure_schema().await.unwrap();
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(TrustGate::new(db));

        // The leaf does not exist yet, so the gate anchors on the (symlinked)
        // parent, canonicalizes IT to the real root, and finds it trusted.
        let via_link = link.join("new.go");
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: via_link.to_str().unwrap().to_string(),
                    content: SRC.into(),
                },
            ))
            .await
            .expect("symlinked path canonicalizes to the trusted real root");

        // Bytes landed at the REAL location the symlink resolves to.
        assert_eq!(
            std::fs::read_to_string(real.path().join("new.go")).unwrap(),
            SRC,
            "create landed under the real canonical root"
        );
    }
}
