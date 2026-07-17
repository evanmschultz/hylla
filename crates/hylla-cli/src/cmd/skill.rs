//! `hylla skill <skill-path>` — runs a [`hylla_skill::SkillDef`] TOML
//! file against the storage backend, printing the resulting
//! [`hylla_skill::SkillResult`] (group + findings + suggested_next +
//! unknowns — never a verdict, SPEC §1.1.20).

use std::num::NonZeroU32;

use anyhow::Context;
use camino::{Utf8Path, Utf8PathBuf};
use clap::Args;
use hylla_model::{ArtifactRef, EdgeQuery, NodeId, Scope, SnapshotPredicate};
use hylla_skill::{GraphSource, ScopeRegistry, SkillDef, run_skill};
use hylla_storage_libsql::{LibsqlError, LibsqlStorage};
use serde::Serialize;

use crate::cmd::common;

/// CLI arguments for `hylla skill`.
#[derive(Debug, Args)]
pub struct SkillArgs {
    /// Path to a skill definition TOML file (see [`hylla_skill::SkillDef`]).
    pub skill_path: Utf8PathBuf,
    /// The artifact the skill def's `scope_key` resolves to.
    #[arg(long)]
    pub artifact_id: String,
    /// The artifact's branch.
    #[arg(long, default_value = "main")]
    pub branch: String,
    /// BFS seed node ids (typically a prior `hylla search`/ingest result).
    /// Repeat `--seed` for multiple seeds.
    #[arg(long = "seed")]
    pub seeds: Vec<String>,
}

/// One suggested follow-up, wire-shaped for `--json` — mirrors
/// [`hylla_skill::SuggestedNext`] field-for-field.
#[derive(Debug, Serialize)]
pub struct SuggestedNextReport {
    /// The node just outside the group's boundary.
    pub node: String,
    /// The kind of the edge that leads to it.
    pub via_edge_kind: String,
}

/// `hylla skill`'s typed result — group + findings + suggested_next +
/// unknowns, matching [`hylla_skill::SkillResult`]'s own "never a
/// verdict" contract field-for-field.
#[derive(Debug, Serialize)]
pub struct SkillReport {
    /// Nodes visited, in BFS discovery order.
    pub nodes: Vec<String>,
    /// The bound this walk was run with.
    pub bound: u32,
    /// True when more nodes were reachable than `bound` allowed in.
    pub truncated: bool,
    /// Observations surfaced while building the group.
    pub findings: Vec<String>,
    /// Deterministic follow-up candidates.
    pub suggested_next: Vec<SuggestedNextReport>,
    /// Free-text gaps the caller should know about.
    pub unknowns: Vec<String>,
}

/// The page size this adapter drains `outgoing_edges` with — an internal
/// implementation detail (not a caller-visible cap): every page is fetched
/// and concatenated until the backend reports no more, so the result is
/// always the COMPLETE edge set regardless of this value (SPEC §1.1.22 NO
/// SILENT CAPS — this is cursor-draining, not truncation).
const EDGE_DRAIN_PAGE_SIZE: u32 = 500;

/// Adapts `&LibsqlStorage` to [`GraphSource`] — the same one-line-forwarding
/// pattern `hylla-mcp`'s own `hylla_skill_run` tool uses, duplicated here
/// (rather than shared) because `hylla-mcp`'s adapter is private to that
/// crate and this CLI has no dependency-direction reason to expose it.
/// Drains `LibsqlStorage::edges_page` in a loop (rather than the `Storage`
/// trait's `edges()` `BoxStream`) so this crate never needs `futures` as a
/// direct dependency for a single call site.
struct StorageSource<'a>(&'a LibsqlStorage);

impl GraphSource for StorageSource<'_> {
    type Error = LibsqlError;

    async fn outgoing_edges(
        &self,
        scope: &Scope,
        id: &NodeId,
        at: Option<SnapshotPredicate>,
    ) -> Result<Vec<hylla_model::Edge>, Self::Error> {
        let limit = NonZeroU32::new(EDGE_DRAIN_PAGE_SIZE).expect("page size constant is non-zero");
        let mut edges = Vec::new();
        let mut after = None;
        loop {
            let page = self
                .0
                .edges_page(
                    EdgeQuery {
                        scope: Some(scope.clone()),
                        from: Some(id.clone()),
                        snapshot: at,
                        ..Default::default()
                    },
                    limit,
                    after,
                )
                .await?;
            let truncated = page.truncated;
            let next = page.next_cursor;
            edges.extend(page.items);
            if !truncated {
                break;
            }
            after = next;
        }
        Ok(edges)
    }

    async fn node_exists_at(
        &self,
        scope: &Scope,
        id: &NodeId,
        at: Option<SnapshotPredicate>,
    ) -> Result<bool, Self::Error> {
        // Drain `nodes_page` (not the `Storage` trait's `BoxStream`, same
        // no-`futures`-dep rationale as `outgoing_edges`), matching `id` —
        // mirrors `read_node_at`. Detects an endpoint whose window closed at the
        // pin while the incident edge's window is still open. A committed pin
        // (`Some`) skips working-band rows; HEAD (`None`, the CLI surface) counts
        // them, matching `get_node` so CLI behavior is unchanged.
        let skip_working = at.is_some();
        let limit = NonZeroU32::new(EDGE_DRAIN_PAGE_SIZE).expect("page size constant is non-zero");
        let mut after = None;
        loop {
            let page = self
                .0
                .nodes_page(
                    hylla_model::NodeQuery {
                        scope: Some(scope.clone()),
                        snapshot: at,
                        ..Default::default()
                    },
                    limit,
                    after,
                )
                .await?;
            if page.items.iter().any(|n| {
                &n.core.id == id && !(skip_working && n.version.version_start.is_working())
            }) {
                return Ok(true);
            }
            if !page.truncated {
                return Ok(false);
            }
            after = page.next_cursor;
        }
    }
}

/// Converts a wire-supplied raw id string into a [`NodeId`]. `NodeId`
/// derives `Deserialize` as a validation-free newtype over a `SmolStr`, so
/// round-tripping through `serde_json` is the only public way to build one
/// from an already-formed id string (the other public constructor,
/// `NodeIdBuilder`, composes a *new* id from segments — not what a seed
/// coming from a prior search/ingest result needs).
fn parse_node_id(raw: String) -> NodeId {
    serde_json::from_value(serde_json::Value::String(raw))
        .expect("NodeId's Deserialize is a validation-free newtype over a String")
}

/// Runs `args.skill_path` against the storage backend `config_path`'s
/// cascade resolves.
pub async fn run(config_path: Option<&Utf8Path>, args: SkillArgs) -> anyhow::Result<SkillReport> {
    let storage = common::open_storage(config_path).await?;

    let toml = std::fs::read_to_string(&args.skill_path)
        .with_context(|| format!("read skill definition file {}", args.skill_path))?;
    let skill_def = SkillDef::from_toml(&toml).context("parse skill definition TOML")?;

    let artifact = ArtifactRef::new(args.artifact_id, args.branch)
        .context("construct ArtifactRef from --artifact-id/--branch")?;
    let mut scopes = ScopeRegistry::new();
    scopes.register(skill_def.scope_key.clone(), Scope::Artifact(artifact));

    let seeds: Vec<NodeId> = args.seeds.into_iter().map(parse_node_id).collect();

    let source = StorageSource(&storage);
    // The CLI is the unbounded/manual skill surface (no lagom pin): read HEAD.
    // The authority-pinned path is the MCP `hylla_skill_run` tool.
    let result = run_skill(&source, &scopes, &skill_def, &seeds, None)
        .await
        .context("run skill")?;

    Ok(SkillReport {
        nodes: result
            .group
            .nodes
            .into_iter()
            .map(|n| n.to_string())
            .collect(),
        bound: result.group.bound.get(),
        truncated: result.group.truncated,
        findings: result.findings.into_iter().map(|f| f.message).collect(),
        suggested_next: result
            .suggested_next
            .into_iter()
            .map(|s| SuggestedNextReport {
                node: s.node.to_string(),
                via_edge_kind: s.via_edge_kind,
            })
            .collect(),
        unknowns: result.unknowns,
    })
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ChangeSet, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeIdBuilder, Snapshot,
        SnapshotWindow,
    };
    use pretty_assertions::assert_eq;

    use super::*;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/cli-skill-fixture", "main").unwrap()
    }

    fn node(artifact: &ArtifactRef, segment: &str) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: "code.Function".into(),
                name: segment.into(),
                locator: None,
                content: None,
                veracity: None,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
        }
    }

    fn imports_edge(artifact: &ArtifactRef, from: &Node, to: &Node) -> Edge {
        Edge {
            from: from.core.id.clone(),
            to: to.core.id.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("imports".into()),
            scope: Scope::Artifact(artifact.clone()),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            version: SnapshotWindow::open(Snapshot::new(1)),
        }
    }

    /// Real, in-process libsql-backed proof: a skill def file on disk, seeded
    /// graph data, and a real bounded-BFS skill run producing group +
    /// suggested_next with no verdict field anywhere in the report type.
    ///
    /// `run` opens its own fresh in-memory storage per call (via
    /// `common::open_storage`), so a store seeded here cannot be handed to
    /// a later `run(...)` call over the same handle. This test therefore
    /// exercises `run_skill` (the exact call `run` itself delegates to,
    /// using this module's own `StorageSource` adapter) against a
    /// hand-opened, hand-seeded store — the real engine call, proven
    /// against real storage, without that process-boundary mismatch.
    #[tokio::test]
    async fn skill_run_returns_a_bounded_graph_group_from_a_real_skill_def_file() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let a = node(&artifact, "a.rs");
        let b = node(&artifact, "b.rs");
        let edges = vec![imports_edge(&artifact, &a, &b)];

        let config_dir = tempfile::tempdir().unwrap();
        let skill_path =
            camino::Utf8PathBuf::from_path_buf(config_dir.path().join("skill.toml")).unwrap();
        std::fs::write(
            &skill_path,
            "name = \"trace-imports\"\nscope_key = \"target\"\nedge_kinds = [\"imports\"]\nbound = 50\n",
        )
        .unwrap();

        let storage = LibsqlStorage::open_in_memory().await.unwrap();
        storage.ensure_schema().await.unwrap();
        storage
            .apply(ChangeSet {
                scope,
                evict_file_paths: Vec::new(),
                nodes: vec![a.clone(), b.clone()],
                edges,
            })
            .await
            .expect("apply");

        let skill_def =
            SkillDef::from_toml(&std::fs::read_to_string(&skill_path).unwrap()).unwrap();
        let mut scopes = ScopeRegistry::new();
        scopes.register(
            skill_def.scope_key.clone(),
            Scope::Artifact(artifact.clone()),
        );
        let source = StorageSource(&storage);
        let result = run_skill(
            &source,
            &scopes,
            &skill_def,
            std::slice::from_ref(&a.core.id),
            None,
        )
        .await
        .expect("run_skill");

        assert_eq!(result.group.nodes, vec![a.core.id, b.core.id]);
        assert!(!result.group.truncated);
    }

    #[tokio::test]
    async fn run_rejects_a_skill_def_file_that_does_not_exist() {
        let config_dir = tempfile::tempdir().unwrap();
        let config_path =
            camino::Utf8PathBuf::from_path_buf(config_dir.path().join("hylla.toml")).unwrap();
        std::fs::write(&config_path, "[storage]\ndb_path = \":memory:\"\n").unwrap();

        let err = run(
            Some(&config_path),
            SkillArgs {
                skill_path: camino::Utf8PathBuf::from_path_buf(
                    config_dir.path().join("missing.toml"),
                )
                .unwrap(),
                artifact_id: "github.com/hylla-io/cli-skill-fixture".to_string(),
                branch: "main".to_string(),
                seeds: Vec::new(),
            },
        )
        .await
        .expect_err("missing skill definition file must be an error");
        assert!(
            err.downcast_ref::<std::io::Error>().is_some(),
            "expected the root cause to be the io::Error from a missing skill definition file, got: {err:#}"
        );
    }
}
