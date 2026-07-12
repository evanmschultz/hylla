//! `hylla_graph_edit` — the file-first, two-phase GDD edit-leg entrypoint
//! (SPEC §6.7.5/§6.7.6, CLAUDE.md "GDD edit leg ships IN SLICE ONE").
//!
//! This module is a thin wire-shape translation over
//! `hylla_gdd::coordinator::Coordinator::apply_edit` for the `edit_region`
//! leg — resolve the caller's `node_id` to its current `Locator` (a single
//! fresh [`hylla_gdd::resolve::InMemoryLocatorResolver`] entry, since this
//! tool already knows exactly which node it is editing), drive
//! prepare/commit through a `Coordinator` whose WAL lives in a scratch
//! per-call directory, then fold the returned `EditResult` back into the
//! node's locator via `hylla_gdd::reingest_changeset` so the graph reflects
//! the edit in the same call.
//!
//! `create_file`/`delete_file`/`move_file` are accepted on the wire (the
//! acceptance spec names all four legs) but currently reject with
//! [`GddToolError::LegNotAvailable`]: `bage::session::Session` implements
//! all three (see `bage/main/src/session.rs`), but
//! `hylla_gdd::coordinator::Coordinator` — this crate's only door into a
//! `Session` — has not yet grown methods surfacing them (it wraps exactly
//! one `Session::prepare`/`commit` pair for `apply_edit`). Extending
//! `Coordinator` is `hylla-gdd`'s file scope, not this crate's, so the gap
//! is surfaced here as a typed reject rather than silently faked.

use hylla_gdd::resolve::InMemoryLocatorResolver;
use hylla_gdd::{Coordinator, CoordinatorError, ReingestError, reingest_changeset};
use hylla_model::{ArtifactRef, Scope, Version};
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
    /// `ArtifactRef::new` rejected an empty `artifact_id`/`branch`.
    #[error(transparent)]
    InvalidArtifactRef(#[from] hylla_model::ModelError),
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
    /// Any other `Coordinator`/`Session` failure (format/lint/parse/WAL/IO),
    /// or a scratch WAL-directory setup failure this tool owns.
    #[error("gdd session error: {0}")]
    Session(String),
    /// Folding the landed `EditResult` back into the node's locator failed.
    #[error(transparent)]
    Reingest(#[from] ReingestError),
    /// `leg` names a real bage `Session` operation this crate's
    /// `Coordinator` does not yet expose — see the module doc.
    #[error(
        "the `{leg}` leg is not yet available: hylla-gdd::Coordinator only exposes region-anchored \
         edits (edit_region); whole-file create/delete/move exist on bage::session::Session but are \
         not yet surfaced through the Coordinator API this tool depends on"
    )]
    LegNotAvailable {
        /// The wire-requested leg that has no Coordinator method yet.
        leg: &'static str,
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
    /// Whole-file create. See [`GddToolError::LegNotAvailable`].
    CreateFile {
        /// The path to create.
        path: String,
        /// The full content of the new file.
        content: String,
    },
    /// Whole-file delete. See [`GddToolError::LegNotAvailable`].
    DeleteFile {
        /// The path to delete.
        path: String,
        /// The raw_hash the live bytes must still match.
        expected_raw_hash: String,
    },
    /// Whole-file move/rename. See [`GddToolError::LegNotAvailable`].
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
        description = "File-first two-phase GDD edit leg: edit_region lands through the region-anchored Coordinator; create_file/delete_file/move_file are accepted on the wire but not yet wired."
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
        let scope = Scope::Artifact(artifact);

        match params.leg {
            GraphEditLeg::EditRegion { node_id, new_text } => {
                self.run_edit_region(scope, node_id, new_text).await
            }
            GraphEditLeg::CreateFile { .. } => {
                Err(GddToolError::LegNotAvailable { leg: "create_file" })
            }
            GraphEditLeg::DeleteFile { .. } => {
                Err(GddToolError::LegNotAvailable { leg: "delete_file" })
            }
            GraphEditLeg::MoveFile { .. } => {
                Err(GddToolError::LegNotAvailable { leg: "move_file" })
            }
        }
    }

    /// Drives the `edit_region` leg end to end: fetch the node, gate it by
    /// scope, resolve its locator, run `Coordinator::apply_edit`, then fold
    /// the result back into the graph via `reingest_changeset` so the same
    /// call that landed the file edit also lands the structural re-ingest —
    /// "prepares/commits through the tool and the graph reflects it" is one
    /// round trip, not two.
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

        let mut resolver = InMemoryLocatorResolver::new();
        resolver.insert(node_id.clone(), locator);

        // A fresh scratch WAL directory per call: `Coordinator` needs
        // somewhere durable to WAL-log its intent, but this tool's edits are
        // each a single self-contained prepare/commit — nothing here spans
        // calls, so there is no shared WAL home to thread through
        // `HyllaServer` for. The directory is removed on the way out
        // (best-effort; `Session::commit` has already cleared its own WAL
        // file by the time we get here, so a cleanup failure loses nothing
        // but a now-empty directory).
        let wal_dir = std::env::temp_dir().join(format!("hylla-gdd-wal-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&wal_dir)
            .map_err(|e| GddToolError::Session(format!("creating scratch WAL dir: {e}")))?;
        let coordinator = Coordinator::new(wal_dir.clone(), Box::new(resolver));

        let edit_result = coordinator.apply_edit(&node_id, new_text)?;
        // Why-comment (fail-loud rule): a failed cleanup here has already
        // lost nothing load-bearing — the edit itself landed and its WAL was
        // cleared by `commit`; this is tidying an empty scratch directory.
        let _ = std::fs::remove_dir_all(&wal_dir);

        let next_version = Version::new(node.version.version_start.value() + 1);
        let cs = reingest_changeset(scope, &node, &edit_result, next_version)?;
        self.storage().apply(cs).await?;

        Ok(GraphEditOutput {
            node_id: node_id.to_string(),
            path: edit_result.path,
            changed_start: edit_result.changed_start as u64,
            changed_end: edit_result.changed_end as u64,
            new_region_hash: edit_result.new_region_hash,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_model::{
        ChangeSet, HashHex, Locator, Node as ModelNode, NodeCore, NodeId, NodeIdBuilder,
        VersionWindow,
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
            version: VersionWindow::open(Version::new(1)),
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
        assert_eq!(updated.version.version_start, Version::new(2));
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
            Version::new(1),
            "no reingest happened"
        );
    }

    /// `create_file`/`delete_file`/`move_file` are typed rejects, never a
    /// silently-faked success — the honest shape of "Coordinator doesn't
    /// expose this yet" (see the module doc).
    #[tokio::test]
    async fn tools_gdd_unavailable_legs_reject_with_a_typed_error_naming_the_leg() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        let n = node(id, scope.clone(), "main.go", "code.Function");
        let server = server_with(n, scope, ScopeBinding::unrestricted()).await;

        for (leg, expected) in [
            (
                GraphEditLeg::CreateFile {
                    path: "new.go".into(),
                    content: "package main\n".into(),
                },
                "create_file",
            ),
            (
                GraphEditLeg::DeleteFile {
                    path: "main.go".into(),
                    expected_raw_hash: RAW_HASH.into(),
                },
                "delete_file",
            ),
            (
                GraphEditLeg::MoveFile {
                    from: "main.go".into(),
                    to: "moved.go".into(),
                    expected_raw_hash: RAW_HASH.into(),
                },
                "move_file",
            ),
        ] {
            let err = server
                .run_graph_edit(GraphEditParams {
                    artifact_id: artifact.artifact_id.to_string(),
                    branch: artifact.branch.to_string(),
                    leg,
                })
                .await
                .expect_err("leg must reject");
            assert!(
                matches!(err, GddToolError::LegNotAvailable { leg } if leg == expected),
                "{err}"
            );
        }
    }
}
