//! `hylla_search` — the search-first MCP tool (SPEC §5.9/§1.1.23): hybrid
//! keyword search over the graph, scope-filtered server-side per §1.1.16.
//!
//! This is a thin `#[tool]` wrapper over [`hylla_search::search`] — it does
//! not reimplement ranking or the imports facet (both already live in
//! `hylla-search`), it only translates the wire-shaped [`SearchParams`] into
//! a [`hylla_model::SearchQuery`], calls through, and drops any hit the
//! caller's [`crate::ScopeBinding`] does not permit before returning.
//!
//! This module also defines [`ToolError`] and [`parse_node_id`], shared by
//! every sibling `tools::*` module in this crate — collecting them here
//! (rather than duplicating per file) keeps the "every tool's error
//! ultimately becomes one `rmcp::ErrorData`" conversion in exactly one
//! place.

use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;

/// Every tool method in this crate ultimately fails with one of these —
/// collected here rather than per-file so the final `Into<rmcp::ErrorData>`
/// conversion lives in exactly one place. `#[error(transparent)]` variants
/// wrap a lower crate's own typed error (never string-matched further up);
/// the remaining variants are conditions only a tool body itself can detect
/// (an id built from malformed request input, a scope-filtered result).
#[derive(Debug, thiserror::Error)]
pub(crate) enum ToolError {
    /// A `hylla-storage` call failed.
    #[error(transparent)]
    Storage(#[from] hylla_storage::StorageError),
    /// A `hylla-search` projection call failed.
    #[error(transparent)]
    Search(#[from] hylla_search::SearchError),
    /// The caller's [`crate::ScopeBinding`] rejected a write or a listed
    /// tool call.
    #[error(transparent)]
    Scope(#[from] crate::McpError),
    /// `ArtifactRef::new` rejected an empty `artifact_id`/`branch` supplied
    /// in tool params.
    #[error(transparent)]
    InvalidArtifactRef(#[from] hylla_model::ModelError),
    /// A node was found but its `kind`/`language` is not visible under the
    /// caller's scope binding — SPEC §1.1.16 requires this to look like "not
    /// found", not to leak the node's existence/kind.
    #[error("node `{id}` is not visible under the current scope binding")]
    NodeNotVisible {
        /// The id that was looked up.
        id: String,
    },
    /// A caller-supplied bound (`max_hops`, `limit`) was zero — every such
    /// bound in this crate's tools is a required, explicit, strictly-positive
    /// cap (SPEC §1.1.22 NO SILENT CAPS: a bound must be a real limit, not a
    /// degenerate no-op one).
    #[error("`{field}` must be greater than zero")]
    ZeroBound {
        /// Which param was zero.
        field: &'static str,
    },
}

impl From<ToolError> for rmcp::ErrorData {
    /// [`ToolError::Scope`] already carries a precise SPEC-named variant tag
    /// via [`crate::McpError`]'s own conversion — reused verbatim rather than
    /// flattened, so a client that branches on `data.hylla_error` still sees
    /// `out-of-scope-write`/`tool-not-enabled`/`filtered-cycle-detected`
    /// exactly as [`crate::McpError`] defines them. Every other variant maps
    /// to a generic internal error: none of them are a case a well-behaved
    /// client should retry-with-different-input, unlike the scope-typed ones.
    fn from(err: ToolError) -> Self {
        match err {
            ToolError::Scope(inner) => inner.into(),
            other => rmcp::ErrorData::internal_error(other.to_string(), None),
        }
    }
}

/// Builds an [`hylla_model::Scope`] from a tool's optional `artifact_id`/
/// `branch` params: both present narrows to that artifact, either absent (or
/// only one present, which this treats the same as neither — a partial pair
/// cannot address anything) means "no scope filter" for a search, or
/// [`hylla_model::Scope::Corpus`] for a direct id lookup where corpus is the
/// explicit fallback (see [`crate::tools::read`]).
pub(crate) fn artifact_scope(
    artifact_id: Option<&str>,
    branch: Option<&str>,
) -> Result<Option<hylla_model::Scope>, ToolError> {
    match (artifact_id, branch) {
        (Some(id), Some(branch)) => Ok(Some(hylla_model::Scope::Artifact(
            hylla_model::ArtifactRef::new(id, branch)?,
        ))),
        _ => Ok(None),
    }
}

/// Converts a wire-supplied raw id string into a [`hylla_model::NodeId`].
///
/// `NodeId` derives `Deserialize` as a transparent newtype over a
/// [`smol_str::SmolStr`] (no extra validation happens there — any string is
/// a well-formed `SmolStr`), so round-tripping through `serde_json` is the
/// only public way to build one from an already-formed id string (the other
/// public constructor, `NodeIdBuilder`, composes a *new* id from segments,
/// which is not what a tool receiving an existing id from a prior
/// search/nav result needs). This can never actually fail given that
/// contract, hence the `expect` rather than a fallible signature every
/// caller would have to thread through for no reachable error case.
pub(crate) fn parse_node_id(raw: impl Into<String>) -> hylla_model::NodeId {
    serde_json::from_value(serde_json::Value::String(raw.into()))
        .expect("NodeId's Deserialize is a validation-free newtype over a String")
}

/// True if `kind`/`language` pass `scope`'s gates — the shared scope-result
/// filter every tool in this crate applies to whatever it read before
/// returning it (SPEC §1.1.16).
pub(crate) fn visible(scope: &crate::ScopeBinding, kind: &str, language: Option<&str>) -> bool {
    scope.allows_kind(kind) && language.is_none_or(|l| scope.allows_language(l))
}

/// Wire params for `hylla_search`.
///
/// `deny_unknown_fields`: an extra/misspelled param (e.g. a caller sending
/// `cursor` back before this unit added the field, or any future typo) must
/// be a loud deserialization error, never a silently-dropped no-op field —
/// SPEC §1.1.22 NO SILENT CAPS applies just as much to "the input you sent
/// was ignored" as it does to output truncation.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchParams {
    /// Free-text query string.
    pub query: String,
    /// Which indexed fields to match `query` against; empty means the
    /// storage adapter's default field set.
    #[serde(default)]
    pub fields: Vec<String>,
    /// Import-site facet filter (SPEC §5.9): when set, this is a dedicated
    /// import-site reverse lookup, not free text.
    #[serde(default)]
    pub imports: Option<String>,
    /// Restrict to one ingested language.
    #[serde(default)]
    pub language: Option<String>,
    /// Strict structural-kind filter (exact match, e.g.
    /// `code.struct_item`) — a `WHERE`-clause exclusion, never a ranking
    /// boost (bake-off fix: `kind` used to only reorder results, never
    /// exclude a mismatched kind).
    #[serde(default)]
    pub kind: Option<String>,
    /// Restrict to one artifact — must be given together with `branch`.
    #[serde(default)]
    pub artifact_id: Option<String>,
    /// The artifact's branch — must be given together with `artifact_id`.
    #[serde(default)]
    pub branch: Option<String>,
    /// Resume a previously-truncated page: the `next_cursor` a prior
    /// `hylla_search` call returned. Omit for the first page.
    #[serde(default)]
    pub cursor: Option<String>,
}

/// One search hit, wire-shaped (plain strings, not `hylla_model` newtypes —
/// see this crate's DTO convention: output types stay `schemars`-derivable
/// without requiring `hylla-model` to depend on `schemars` itself).
#[derive(Debug, Serialize, JsonSchema)]
pub struct SearchHitDto {
    /// The matched node's id.
    pub id: String,
    /// Structural kind of the matched node.
    pub kind: String,
    /// Human-readable display name.
    pub name: String,
    /// Ingested language of the matched node, if applicable.
    pub language: Option<String>,
    /// Relevance score; adapter-defined scale, higher is more relevant.
    pub score: f32,
}

/// `hylla_search` output: the scope-filtered hit page plus the storage
/// adapter's own truncation signal (SPEC §1.1.22 NO SILENT CAPS — this tool
/// never re-truncates on top of what storage already reported).
#[derive(Debug, Serialize, JsonSchema)]
pub struct SearchOutput {
    /// The scope-visible hits, in ranked order.
    pub items: Vec<SearchHitDto>,
    /// True when the underlying storage page was cut short by an internal
    /// limit — reported, never silent.
    pub truncated: bool,
    /// Opaque resume token for the next page, if `truncated`.
    pub next_cursor: Option<String>,
}

#[tool_router(router = search_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Hybrid keyword+vector search over the graph (SPEC §5.9/§1.1.23
    /// search-first). Dispatches to the imports facet when `imports` is set,
    /// otherwise runs qualified-identifier-aware keyword search — see
    /// [`hylla_search::search`] for the full ranking contract this wraps.
    #[tool(
        name = "hylla_search",
        description = "Hybrid keyword+vector search over the graph, scope-filtered."
    )]
    async fn hylla_search_tool(
        &self,
        Parameters(params): Parameters<SearchParams>,
    ) -> Result<Json<SearchOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_search")?;
        self.run_search(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
}

impl HyllaServer {
    async fn run_search(&self, params: SearchParams) -> Result<SearchOutput, ToolError> {
        let scope = artifact_scope(params.artifact_id.as_deref(), params.branch.as_deref())?;
        let query = hylla_model::SearchQuery {
            query: params.query,
            fields: params.fields.into_iter().map(Into::into).collect(),
            imports: params.imports.map(Into::into),
            language: params.language.map(Into::into),
            kind: params.kind.map(Into::into),
            scope,
            after: params.cursor.map(hylla_model::Cursor::new),
        };
        let page = hylla_search::search(self.storage(), query).await?;

        let scope_binding = self.scope();
        let items = page
            .items
            .into_iter()
            .filter(|hit| visible(scope_binding, hit.kind.as_str(), hit.language.as_deref()))
            .map(|hit| SearchHitDto {
                id: hit.id.to_string(),
                kind: hit.kind.to_string(),
                name: hit.name.to_string(),
                language: hit.language.map(|l| l.to_string()),
                score: hit.score,
            })
            .collect();

        Ok(SearchOutput {
            items,
            truncated: page.truncated,
            next_cursor: page.next_cursor.map(|c| c.to_string()),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_model::{
        ArtifactRef, ChangeSet, Node, NodeCore, NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
    };
    use hylla_storage_libsql::LibsqlStorage;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::ScopeBinding;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/mcp-search-fixture", "main").unwrap()
    }

    fn node(artifact: &ArtifactRef, segment: &str, kind: &str, name: &str) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: kind.into(),
                name: name.into(),
                locator: None,
                content: None,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
        }
    }

    async fn server_with(nodes: Vec<Node>, scope: ScopeBinding) -> HyllaServer {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .ensure_search_schema()
            .await
            .expect("ensure_search_schema");
        if !nodes.is_empty() {
            let artifact_scope = nodes[0].core.scope.clone();
            storage
                .apply(ChangeSet {
                    scope: artifact_scope,
                    evict_file_paths: Vec::new(),
                    nodes,
                    edges: Vec::new(),
                })
                .await
                .expect("apply");
        }
        HyllaServer::new(scope, Arc::new(storage))
    }

    #[tokio::test]
    async fn hylla_search_returns_a_typed_scope_visible_hit() {
        let artifact = artifact();
        let target = node(
            &artifact,
            "target.rs",
            "code.Function",
            "distinctivesearchtool",
        );
        let server = server_with(vec![target.clone()], ScopeBinding::unrestricted()).await;

        let out = server
            .run_search(SearchParams {
                query: "distinctivesearchtool".into(),
                fields: Vec::new(),
                imports: None,
                language: None,
                kind: None,
                artifact_id: None,
                branch: None,
                cursor: None,
            })
            .await
            .expect("search");

        assert_eq!(out.items.len(), 1);
        assert_eq!(out.items[0].id, target.core.id.to_string());
        assert_eq!(out.items[0].kind, "code.Function");
        assert!(!out.truncated);
    }

    #[tokio::test]
    async fn hylla_search_drops_hits_outside_the_scope_bindings_kind_allow_list() {
        let artifact = artifact();
        let target = node(&artifact, "target.rs", "code.Class", "scopefilteredhit");
        let mut scope = ScopeBinding::unrestricted();
        scope.kinds_allow = Some(std::collections::HashSet::from([String::from(
            "code.Function",
        )]));
        let server = server_with(vec![target], scope).await;

        let out = server
            .run_search(SearchParams {
                query: "scopefilteredhit".into(),
                fields: Vec::new(),
                imports: None,
                language: None,
                kind: None,
                artifact_id: None,
                branch: None,
                cursor: None,
            })
            .await
            .expect("search");

        assert!(
            out.items.is_empty(),
            "a code.Class hit must be dropped under a code.Function-only allow list"
        );
    }

    #[tokio::test]
    async fn hylla_search_cursor_resumes_a_truncated_page_with_no_overlap() {
        let artifact = artifact();
        let total = 25;
        let mut nodes = Vec::with_capacity(total);
        for i in 0..total {
            let mut n = node(&artifact, &format!("mcpcursor{i}.rs"), "code.Function", "x");
            n.core.name = "mcpcursortargetterm".into();
            nodes.push(n);
        }
        let server = server_with(nodes, ScopeBinding::unrestricted()).await;

        let page1 = server
            .run_search(SearchParams {
                query: "mcpcursortargetterm".into(),
                fields: Vec::new(),
                imports: None,
                language: None,
                kind: None,
                artifact_id: None,
                branch: None,
                cursor: None,
            })
            .await
            .expect("page 1 search");
        assert!(page1.truncated);
        let cursor = page1
            .next_cursor
            .clone()
            .expect("truncated page has a cursor");

        let page2 = server
            .run_search(SearchParams {
                query: "mcpcursortargetterm".into(),
                fields: Vec::new(),
                imports: None,
                language: None,
                kind: None,
                artifact_id: None,
                branch: None,
                cursor: Some(cursor),
            })
            .await
            .expect("page 2 search");
        assert!(!page2.truncated);
        assert_eq!(page2.items.len(), 5);

        let page1_ids: std::collections::HashSet<_> =
            page1.items.iter().map(|h| h.id.clone()).collect();
        assert!(
            page2.items.iter().all(|h| !page1_ids.contains(&h.id)),
            "page 2 must be byte-distinct from page 1, not a re-fetch of the same first page"
        );
    }

    /// The bake-off bug this unit fixes, exercised through the wire tool: a
    /// `kind` param must strictly exclude a mismatched kind, not merely
    /// reorder it.
    #[tokio::test]
    async fn hylla_search_kind_param_returns_only_the_requested_kind() {
        let artifact = artifact();
        let struct_node = node(&artifact, "struct.rs", "code.struct_item", "mcpkindprobe");
        let fn_node = node(&artifact, "fn.rs", "code.function_item", "mcpkindprobe");
        let server = server_with(
            vec![struct_node.clone(), fn_node],
            ScopeBinding::unrestricted(),
        )
        .await;

        let out = server
            .run_search(SearchParams {
                query: "mcpkindprobe".into(),
                fields: Vec::new(),
                imports: None,
                language: None,
                kind: Some("code.struct_item".into()),
                artifact_id: None,
                branch: None,
                cursor: None,
            })
            .await
            .expect("kind-filtered search");

        assert_eq!(out.items.len(), 1);
        assert_eq!(out.items[0].id, struct_node.core.id.to_string());
        assert_eq!(out.items[0].kind, "code.struct_item");
    }

    #[tokio::test]
    async fn hylla_search_tool_rejects_an_unknown_wire_param_instead_of_silently_ignoring_it() {
        let err = serde_json::from_value::<SearchParams>(serde_json::json!({
            "query": "anything",
            "not_a_real_param": "xyz",
        }))
        .expect_err("an unknown field must fail deserialization, not be silently dropped");
        assert!(err.to_string().contains("not_a_real_param"));
    }

    #[test]
    fn parse_node_id_round_trips_a_raw_string() {
        let artifact = artifact();
        let id = NodeIdBuilder::new(&artifact).segment("a.rs").build();
        let parsed = parse_node_id(id.to_string());
        assert_eq!(parsed, id);
    }

    #[test]
    fn artifact_scope_requires_both_fields_present() {
        assert_eq!(artifact_scope(Some("a"), None).unwrap(), None);
        assert_eq!(artifact_scope(None, Some("main")).unwrap(), None);
        assert!(artifact_scope(Some("a"), Some("main")).unwrap().is_some());
    }
}
