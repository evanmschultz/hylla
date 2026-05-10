// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"encoding/json"
	"fmt"
	"sort"
	"strings"
	"time"

	"github.com/mark3labs/mcp-go/mcp"
	mcpserver "github.com/mark3labs/mcp-go/server"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// registerTools wires MCP tools to their handlers.
func (s *mcpServer) registerTools(server *mcpserver.MCPServer) {
	if s == nil || server == nil {
		return
	}
	server.AddTool(mcp.NewTool(
		"hylla.graph.list",
		mcp.WithDescription("List configured graphs and defaults."),
	), s.handleGraphList)

	server.AddTool(mcp.NewTool(
		"hylla.config.refresh",
		mcp.WithDescription("Reload config and refresh graph registry."),
		mcp.WithString("config_path", mcp.Description("Optional config path override")),
	), s.handleConfigRefresh)

	server.AddTool(mcp.NewTool(
		"hylla.dql.query",
		mcp.WithDescription("Run ad-hoc DQL queries (guardrailed; no mutations)."),
		mcp.WithString("query", mcp.Required(), mcp.Description("DQL query")),
		mcp.WithString("artifact_ref", mcp.Description("Artifact ref for enrichment checks (artifact_id or artifact_id@branch)")),
		mcp.WithString("branch", mcp.Description("Optional branch override for artifact_ref scope")),
		mcp.WithString("graph_ref", mcp.Description("Graph registry key")),
		mcp.WithObject(
			"vars",
			// Keep schema broad here for cross-client compatibility; handler binding
			// still enforces map[string]string for execution.
			mcp.Description("DQL variables map"),
		),
	), s.handleDQLQuery)

	server.AddTool(mcp.NewTool(
		"hylla.artifact.overview",
		mcp.WithDescription("Summarize artifact metadata with example nodes."),
		mcp.WithString("artifact_ref", mcp.Required(), mcp.Description("Artifact ref (artifact_id or artifact_id@branch)")),
		mcp.WithString("branch", mcp.Description("Optional branch override for artifact_ref scope")),
		mcp.WithString("graph_ref", mcp.Description("Graph registry key")),
		mcp.WithNumber("limit", mcp.Description("Max items per section")),
		mcp.WithBoolean("include_summary", mcp.Description("Include summaries in results")),
		mcp.WithNumber("snapshot", mcp.Description("Optional ingest snapshot override for historical browsing")),
	), s.handleRepoOverview)

	server.AddTool(mcp.NewTool(
		"hylla.artifact.metadata",
		mcp.WithDescription("Return normalized artifact metadata and decoded cost rollups for one artifact branch."),
		mcp.WithString("artifact_ref", mcp.Required(), mcp.Description("Artifact ref (artifact_id or artifact_id@branch)")),
		mcp.WithString("branch", mcp.Description("Optional branch override for artifact_ref scope")),
		mcp.WithString("graph_ref", mcp.Description("Graph registry key")),
	), s.handleRepoMetadata)

	server.AddTool(mcp.NewTool(
		"hylla.artifact.list",
		mcp.WithDescription("List artifact refs available in the selected graph."),
		mcp.WithString("graph_ref", mcp.Description("Graph registry key")),
		mcp.WithNumber("limit", mcp.Description("Max repos to return")),
	), s.handleRepoList)

	server.AddTool(mcp.NewTool(
		"hylla.run.list",
		mcp.WithDescription("List historical LLM runs assembled from the durable llm.Call ledger."),
		mcp.WithString("artifact_ref", mcp.Description("Artifact ref (artifact_id or artifact_id@branch)")),
		mcp.WithString("branch", mcp.Description("Optional branch override for artifact_ref scope")),
		mcp.WithString("graph_ref", mcp.Description("Graph registry key")),
		mcp.WithNumber("limit", mcp.Description("Max historical runs to return")),
	), s.handleRunList)

	server.AddTool(mcp.NewTool(
		"hylla.run.get",
		mcp.WithDescription("Return one historical LLM run plus its durable per-call records."),
		mcp.WithString("run_id", mcp.Required(), mcp.Description("Historical run ID")),
		mcp.WithString("artifact_ref", mcp.Description("Optional artifact ref (artifact_id or artifact_id@branch)")),
		mcp.WithString("branch", mcp.Description("Optional branch override for artifact_ref scope")),
		mcp.WithString("graph_ref", mcp.Description("Graph registry key")),
	), s.handleRunGet)

	server.AddTool(mcp.NewTool(
		"hylla.search",
		mcp.WithDescription("Hybrid search across keyword and vector signals (deduped with metadata)."),
		mcp.WithArray(
			"search_types",
			mcp.Description("Search modes to run"),
			mcp.WithStringEnumItems([]string{"keyword", "vector"}),
		),
		mcp.WithString("query", mcp.Description("Search terms")),
		mcp.WithString("visibility_mode", mcp.Description("public_only|include_private"), mcp.Enum(searchVisibilityModePublicOnly, searchVisibilityModeIncludePrivate)),
		mcp.WithString("test_mode", mcp.Description("hide_tests|include_tests"), mcp.Enum(searchTestModeHideTests, searchTestModeIncludeTests)),
		mcp.WithString("internal_mode", mcp.Description("include_internal|only_internal|exclude_internal"), mcp.Enum(searchInternalModeIncludeInternal, searchInternalModeOnlyInternal, searchInternalModeExcludeInternal)),
		mcp.WithString("id_search_mode", mcp.Description("tail_symbol|exact_full_id"), mcp.Enum(searchIDSearchModeTailSymbol, searchIDSearchModeExactFullID)),
		mcp.WithArray(
			"fields",
			mcp.Description("Fields to search"),
			mcp.WithStringEnumItems([]string{"summary", "docstring", "content"}),
		),
		mcp.WithString("field", mcp.Description("Embedding field"), mcp.Enum("summary", "content", "docstring")),
		mcp.WithArray("vector", mcp.Description("Embedding vector"), mcp.WithNumberItems()),
		mcp.WithString("query_text", mcp.Description("Optional text to embed for the query")),
		mcp.WithString("embedding_model", mcp.Description("Optional embedding model override")),
		mcp.WithString("node_type", mcp.Description("block|package|project|any"), mcp.Enum("block", "package", "project", "any")),
		mcp.WithNumber("limit", mcp.Description("Max results per type")),
		mcp.WithString("artifact_ref", mcp.Description("Artifact ref (artifact_id or artifact_id@branch)")),
		mcp.WithString("branch", mcp.Description("Optional branch override for artifact_ref scope")),
		mcp.WithNumber("snapshot", mcp.Description("Optional ingest snapshot override for historical browsing")),
		mcp.WithString("graph_ref", mcp.Description("Graph registry key")),
	), s.handleSearch)

	server.AddTool(mcp.NewTool(
		"hylla.search.keyword",
		mcp.WithDescription("Keyword search across summaries/docstrings/content."),
		mcp.WithString("query", mcp.Required(), mcp.Description("Search terms")),
		mcp.WithString("visibility_mode", mcp.Description("public_only|include_private"), mcp.Enum(searchVisibilityModePublicOnly, searchVisibilityModeIncludePrivate)),
		mcp.WithString("test_mode", mcp.Description("hide_tests|include_tests"), mcp.Enum(searchTestModeHideTests, searchTestModeIncludeTests)),
		mcp.WithString("internal_mode", mcp.Description("include_internal|only_internal|exclude_internal"), mcp.Enum(searchInternalModeIncludeInternal, searchInternalModeOnlyInternal, searchInternalModeExcludeInternal)),
		mcp.WithString("id_search_mode", mcp.Description("tail_symbol|exact_full_id"), mcp.Enum(searchIDSearchModeTailSymbol, searchIDSearchModeExactFullID)),
		mcp.WithArray(
			"fields",
			mcp.Description("Fields to search"),
			mcp.WithStringEnumItems([]string{"summary", "docstring", "content"}),
		),
		mcp.WithString("node_type", mcp.Description("block|package|project|any"), mcp.Enum("block", "package", "project", "any")),
		mcp.WithNumber("limit", mcp.Description("Max results per type")),
		mcp.WithString("artifact_ref", mcp.Description("Artifact ref (artifact_id or artifact_id@branch)")),
		mcp.WithString("branch", mcp.Description("Optional branch override for artifact_ref scope")),
		mcp.WithNumber("snapshot", mcp.Description("Optional ingest snapshot override for historical browsing")),
		mcp.WithString("graph_ref", mcp.Description("Graph registry key")),
	), s.handleKeywordSearch)

	server.AddTool(mcp.NewTool(
		"hylla.search.vector",
		mcp.WithDescription("Vector similarity search over embeddings."),
		mcp.WithString("field", mcp.Required(), mcp.Description("Embedding field"), mcp.Enum("summary", "content", "docstring")),
		mcp.WithArray("vector", mcp.Description("Embedding vector"), mcp.WithNumberItems()),
		mcp.WithString("query_text", mcp.Description("Optional text to embed for the query")),
		mcp.WithString("embedding_model", mcp.Description("Optional embedding model override")),
		mcp.WithString("visibility_mode", mcp.Description("public_only|include_private"), mcp.Enum(searchVisibilityModePublicOnly, searchVisibilityModeIncludePrivate)),
		mcp.WithString("test_mode", mcp.Description("hide_tests|include_tests"), mcp.Enum(searchTestModeHideTests, searchTestModeIncludeTests)),
		mcp.WithString("internal_mode", mcp.Description("include_internal|only_internal|exclude_internal"), mcp.Enum(searchInternalModeIncludeInternal, searchInternalModeOnlyInternal, searchInternalModeExcludeInternal)),
		mcp.WithString("node_type", mcp.Description("block|package|project|any"), mcp.Enum("block", "package", "project", "any")),
		mcp.WithNumber("limit", mcp.Description("Max results per type")),
		mcp.WithString("artifact_ref", mcp.Description("Artifact ref (artifact_id or artifact_id@branch)")),
		mcp.WithString("branch", mcp.Description("Optional branch override for artifact_ref scope")),
		mcp.WithNumber("snapshot", mcp.Description("Optional ingest snapshot override for historical browsing")),
		mcp.WithString("graph_ref", mcp.Description("Graph registry key")),
	), s.handleVectorSearch)

	server.AddTool(mcp.NewTool(
		"hylla.refs.find",
		mcp.WithDescription("Find inbound/outbound references for a node."),
		mcp.WithString("artifact_ref", mcp.Required(), mcp.Description("Artifact ref (artifact_id or artifact_id@branch)")),
		mcp.WithString("branch", mcp.Description("Optional branch override for artifact_ref scope")),
		mcp.WithString("node_id", mcp.Required(), mcp.Description("Stable node ID")),
		mcp.WithString("node_type", mcp.Description("block|package"), mcp.Enum("block", "package")),
		mcp.WithString("direction", mcp.Description("inbound|outbound"), mcp.Enum("inbound", "outbound")),
		mcp.WithString("traversal_scope", mcp.Description("artifact|source|global edge expansion scope"), mcp.Enum(traversalScopeArtifact, traversalScopeSource, traversalScopeGlobal)),
		mcp.WithNumber("limit", mcp.Description("Max references")),
		mcp.WithNumber("snapshot", mcp.Description("Optional ingest snapshot override for historical browsing")),
		mcp.WithString("graph_ref", mcp.Description("Graph registry key")),
	), s.handleFindReferences)

	server.AddTool(mcp.NewTool(
		"hylla.graph.nav",
		mcp.WithDescription("Traverse graph edges with recursion."),
		mcp.WithString("artifact_ref", mcp.Required(), mcp.Description("Artifact ref (artifact_id or artifact_id@branch)")),
		mcp.WithString("branch", mcp.Description("Optional branch override for artifact_ref scope")),
		mcp.WithString("node_id", mcp.Required(), mcp.Description("Stable node ID")),
		mcp.WithString("edge", mcp.Required(), mcp.Description("Edge to traverse"), mcp.Enum("contains", "code.contains", "depends_on", "code.depends_on", "depends_on_package", "code.depends_on_package", "defines_value_of", "code.defines_value_of")),
		mcp.WithString("direction", mcp.Description("inbound|outbound"), mcp.Enum("inbound", "outbound")),
		mcp.WithString("traversal_scope", mcp.Description("artifact|source|global edge expansion scope"), mcp.Enum(traversalScopeArtifact, traversalScopeSource, traversalScopeGlobal)),
		mcp.WithNumber("depth", mcp.Description("Recurse depth (max guardrail)")),
		mcp.WithNumber("limit", mcp.Description("Max roots")),
		mcp.WithNumber("snapshot", mcp.Description("Optional ingest snapshot override for historical browsing")),
		mcp.WithString("graph_ref", mcp.Description("Graph registry key")),
	), s.handleGraphNav)

	server.AddTool(mcp.NewTool(
		"hylla.node.full",
		mcp.WithDescription("Expand a node with all predicates and reverse edges."),
		mcp.WithString("artifact_ref", mcp.Required(), mcp.Description("Artifact ref (artifact_id or artifact_id@branch)")),
		mcp.WithString("branch", mcp.Description("Optional branch override for artifact_ref scope")),
		mcp.WithString("node_id", mcp.Required(), mcp.Description("Stable node ID")),
		mcp.WithString("detail_mode", mcp.Description("normal|raw"), mcp.Enum(nodeFullDetailModeNormal, nodeFullDetailModeRaw)),
		mcp.WithString("traversal_scope", mcp.Description("artifact|source|global reverse-edge expansion scope"), mcp.Enum(traversalScopeArtifact, traversalScopeSource, traversalScopeGlobal)),
		mcp.WithString("graph_ref", mcp.Description("Graph registry key")),
		mcp.WithNumber("limit", mcp.Description("Max reverse edges")),
		mcp.WithNumber("snapshot", mcp.Description("Optional ingest snapshot override for historical browsing")),
	), s.handleNodeFull)

	server.AddTool(mcp.NewTool(
		"hylla.ingest",
		mcp.WithDescription("Ingest a source snapshot into one artifact graph (structural or enrichment modes)."),
		mcp.WithString("source_dir", mcp.Description("Local source path to ingest")),
		mcp.WithString("source_url", mcp.Description("GitHub source URL to ingest (https://github.com/org/repo.git)")),
		mcp.WithString("artifact_id", mcp.Description("Override artifact_id (default: canonical source repo id when available)")),
		mcp.WithString("branch", mcp.Description("Override git branch")),
		mcp.WithString("commit", mcp.Description("Override git commit hash")),
		mcp.WithString("ref", mcp.Description("Git ref to checkout (tag/branch/commit)")),
		mcp.WithString("version", mcp.Description("Semver tag to checkout (GitHub release/tag)")),
		mcp.WithString("target_goos", mcp.Description("Override GOOS for build-tag evaluation (for example: windows, linux, darwin)")),
		mcp.WithString("target_goarch", mcp.Description("Override GOARCH for build-tag evaluation (for example: amd64, arm64)")),
		mcp.WithArray("build_tags", mcp.Description("Additional Go build tags (equivalent to `-tags`)"), mcp.WithStringItems()),
		mcp.WithString("run_id", mcp.Description("Override ingest run ID")),
		mcp.WithBoolean("stream", mcp.Description("Stream progress in the tool response (blocks until completion).")),
		mcp.WithBoolean("interactive", mcp.Description("Return a multi-step prompt when version is unspecified.")),
		mcp.WithString(
			"enrichment_mode", mcp.Description("structural_only|embeddings_only|full_enrichment"),
			mcp.Enum(core.EnrichmentModeStructuralOnly, core.EnrichmentModeEmbeddingsOnly, core.EnrichmentModeFull),
		),
		mcp.WithString("graph_ref", mcp.Description("Graph registry key")),
	), s.handleIngest)

	server.AddTool(mcp.NewTool(
		"hylla.task.get",
		mcp.WithDescription("Get task status for a task ID."),
		mcp.WithString("task_id", mcp.Required(), mcp.Description("Task ID")),
	), s.handleTaskGet)
}

// handleGraphList returns configured graph metadata.
func (s *mcpServer) handleGraphList(_ context.Context, _ mcp.CallToolRequest) (*mcp.CallToolResult, error) {
	if s == nil || s.registry == nil {
		return toolError(fmt.Errorf("graph registry is not configured"))
	}
	response := s.registry.list()
	return toolResult(response)
}

// handleConfigRefresh reloads config and refreshes the graph registry.
func (s *mcpServer) handleConfigRefresh(_ context.Context, req mcp.CallToolRequest) (*mcp.CallToolResult, error) {
	if s == nil {
		return toolError(fmt.Errorf("mcp server is nil"))
	}
	var args configRefreshArgs
	if err := req.BindArguments(&args); err != nil {
		return toolError(fmt.Errorf("parse arguments: %w", err))
	}
	options := s.options
	if strings.TrimSpace(args.ConfigPath) != "" {
		options.ConfigPath = strings.TrimSpace(args.ConfigPath)
	}
	refreshed, err := ResolveConfig(options)
	if err != nil {
		return toolError(err)
	}
	if _, err := configureLLMMetadataStore(context.Background(), refreshed, true); err != nil {
		return toolError(err)
	}
	registry, err := newGraphRegistry(s.logger, refreshed, s.schema, s.storage)
	if err != nil {
		return toolError(err)
	}
	s.config = refreshed
	s.registry = registry
	s.options = options
	response := configRefreshResponse{
		ConfigPath:        strings.TrimSpace(refreshed.Meta.ConfigPath),
		graphListResponse: registry.list(),
	}
	return toolResult(response)
}

// handleDQLQuery executes an ad-hoc DQL query with guardrails.
func (s *mcpServer) handleDQLQuery(ctx context.Context, req mcp.CallToolRequest) (*mcp.CallToolResult, error) {
	if s == nil {
		return toolError(fmt.Errorf("mcp server is nil"))
	}
	var args dqlQueryArgs
	if err := req.BindArguments(&args); err != nil {
		return toolError(fmt.Errorf("parse arguments: %w", err))
	}
	if strings.TrimSpace(args.Query) == "" {
		return toolError(fmt.Errorf("query is empty"))
	}
	graph, err := s.registry.selectGraph(args.GraphRef)
	if err != nil {
		return toolError(err)
	}
	storage, err := graph.requireDgraphStorage()
	if err != nil {
		return toolError(err)
	}
	vars := normalizeDQLVars(args.Vars)
	if err := s.guard.Validate(args.Query, vars); err != nil {
		return toolError(err)
	}
	needs := detectQueryNeeds(args.Query)
	if needs.requiresMetadata() {
		repoRef, err := parseScopedRepoRef(args.ArtifactRef, args.Branch)
		if err != nil {
			return toolError(err)
		}
		if repoRef.ArtifactID == "" {
			return toolError(fmt.Errorf("artifact_ref is required for summary/embedding queries"))
		}
		repoRef, err = s.resolveScopedRepoRef(ctx, graph, repoRef)
		if err != nil {
			return toolError(err)
		}
		if err := s.ensureQueryMetadata(ctx, graph, repoRef, needs); err != nil {
			return toolError(err)
		}
	}
	raw, err := storage.Query(ctx, args.Query, vars)
	if err != nil {
		return toolError(err)
	}
	return toolResult(map[string]any{
		"graph_ref": graph.name,
		"response":  json.RawMessage(raw),
	})
}

// handleRepoOverview returns a high-level artifact summary.
func (s *mcpServer) handleRepoOverview(ctx context.Context, req mcp.CallToolRequest) (*mcp.CallToolResult, error) {
	if s == nil {
		return toolError(fmt.Errorf("mcp server is nil"))
	}
	var args repoOverviewArgs
	if err := req.BindArguments(&args); err != nil {
		return toolError(fmt.Errorf("parse arguments: %w", err))
	}
	repoRef, err := parseScopedRepoRef(args.ArtifactRef, args.Branch)
	if err != nil {
		return toolError(err)
	}
	limit, err := normalizeLimit(args.Limit, 10, 50)
	if err != nil {
		return toolError(err)
	}
	graph, err := s.registry.selectGraph(args.GraphRef)
	if err != nil {
		return toolError(err)
	}
	repoRef, err = s.resolveScopedRepoRef(ctx, graph, repoRef)
	if err != nil {
		return toolError(err)
	}
	metadata, exists, err := graph.loadRepoMetadata(ctx, repoRef)
	if err != nil {
		return toolError(err)
	}
	if !exists {
		return toolError(fmt.Errorf("artifact metadata not found for %s", repoRef.String()))
	}
	storage, err := graph.requireDgraphStorage()
	if err != nil {
		return toolError(err)
	}
	includeSummary := args.IncludeSummary && metadata.SummaryAvailable
	snapshot := activeSnapshotForMetadata(metadata)
	if args.Snapshot > 0 {
		snapshot = args.Snapshot
	}
	query := buildRepoOverviewQuery(repoRef, snapshot, limit, includeSummary)
	raw, err := storage.Query(ctx, query, nil)
	if err != nil {
		return toolError(err)
	}
	raw, err = normalizeRepoOverviewPayload(raw)
	if err != nil {
		return toolError(err)
	}
	return toolResult(map[string]any{
		"graph_ref":       graph.name,
		"include_summary": includeSummary,
		"response":        json.RawMessage(raw),
	})
}

// repoMetadataItem captures one normalized artifact metadata row for direct MCP lookup.
type repoMetadataItem struct {
	ArtifactRef          string               `json:"artifact_ref"`                     // ArtifactRef is the artifact-level identifier.
	Branch               string               `json:"branch,omitempty"`                 // Branch is the git branch for this row.
	CurrentSnapshot      int64                `json:"current_snapshot,omitempty"`       // CurrentSnapshot is the activated snapshot number.
	IngestSnapshot       int64                `json:"ingest_snapshot,omitempty"`        // IngestSnapshot is the latest structural snapshot.
	SourceURL            string               `json:"source_url,omitempty"`             // SourceURL is the canonical source URL when known.
	ArtifactSubpath      string               `json:"artifact_subpath,omitempty"`       // ArtifactSubpath is the artifact path relative to the source root.
	TargetCommit         string               `json:"target_commit,omitempty"`          // TargetCommit is the currently targeted commit hash.
	LastProcessedCommit  string               `json:"last_processed_commit,omitempty"`  // LastProcessedCommit is the last activated commit hash.
	LastProcessedTag     string               `json:"last_processed_tag,omitempty"`     // LastProcessedTag is the last activated tag, when applicable.
	LastStructuralCommit string               `json:"last_structural_commit,omitempty"` // LastStructuralCommit is the latest structurally ingested commit.
	LastEmbeddingCommit  string               `json:"last_embedding_commit,omitempty"`  // LastEmbeddingCommit is the latest embeddings-only commit.
	LastEnrichmentCommit string               `json:"last_enrichment_commit,omitempty"` // LastEnrichmentCommit is the latest full-enrichment commit.
	LatestTag            string               `json:"latest_tag,omitempty"`             // LatestTag is the latest reachable git tag.
	LatestRelease        string               `json:"latest_release,omitempty"`         // LatestRelease is the latest GitHub release tag.
	ModuleVersion        string               `json:"module_version,omitempty"`         // ModuleVersion is the module version observed at ingest time.
	GitDescribe          string               `json:"git_describe,omitempty"`           // GitDescribe is the git describe output observed at ingest time.
	EnrichmentMode       string               `json:"enrichment_mode,omitempty"`        // EnrichmentMode reports structural_only|embeddings_only|full_enrichment.
	SummaryAvailable     bool                 `json:"summary_available,omitempty"`      // SummaryAvailable reports whether summaries are available.
	EmbeddingMode        string               `json:"embedding_mode,omitempty"`         // EmbeddingMode reports the embedding mode used for this artifact.
	EnrichmentStatus     string               `json:"enrichment_status,omitempty"`      // EnrichmentStatus reports the latest enrichment lifecycle state.
	EnrichmentError      string               `json:"enrichment_error,omitempty"`       // EnrichmentError records the last enrichment failure message.
	EnrichmentStartedAt  string               `json:"enrichment_started_at,omitempty"`  // EnrichmentStartedAt marks when the latest enrichment run began.
	EnrichmentEndedAt    string               `json:"enrichment_ended_at,omitempty"`    // EnrichmentEndedAt marks when the latest enrichment run ended.
	EnrichmentModels     string               `json:"enrichment_models,omitempty"`      // EnrichmentModels records summary model selections as JSON.
	EmbeddingModel       string               `json:"embedding_model,omitempty"`        // EmbeddingModel records the embedding model selection.
	ProcessedAt          string               `json:"processed_at,omitempty"`           // ProcessedAt is the latest ingest timestamp.
	LLMCostSummary       *core.LLMCostSummary `json:"llm_cost_summary,omitempty"`       // LLMCostSummary is the decoded latest-run and lineage cost rollup.
}

// handleRepoMetadata returns one normalized artifact metadata row without node overview payloads.
func (s *mcpServer) handleRepoMetadata(ctx context.Context, req mcp.CallToolRequest) (*mcp.CallToolResult, error) {
	if s == nil {
		return toolError(fmt.Errorf("mcp server is nil"))
	}
	var args repoMetadataArgs
	if err := req.BindArguments(&args); err != nil {
		return toolError(fmt.Errorf("parse arguments: %w", err))
	}
	repoRef, err := parseScopedRepoRef(args.ArtifactRef, args.Branch)
	if err != nil {
		return toolError(err)
	}
	graph, err := s.registry.selectGraph(args.GraphRef)
	if err != nil {
		return toolError(err)
	}
	repoRef, err = s.resolveScopedRepoRef(ctx, graph, repoRef)
	if err != nil {
		return toolError(err)
	}
	storage, err := graph.requireDgraphStorage()
	if err != nil {
		return toolError(err)
	}
	metadata, ok, err := storage.LoadArtifactMetadata(ctx, repoRef)
	if err != nil {
		return toolError(err)
	}
	if !ok {
		return toolError(fmt.Errorf("artifact metadata not found for %s", repoRef.String()))
	}
	item, err := normalizeRepoMetadataItem(metadata)
	if err != nil {
		return toolError(err)
	}
	return toolResult(map[string]any{
		"graph_ref": graph.name,
		"source":    "artifact.Metadata",
		"metadata":  item,
	})
}

// repoListItem captures one artifact row returned by hylla.artifact.list.
type repoListItem struct {
	ArtifactRef          string               `json:"artifact_ref"`                     // ArtifactRef is the artifact-level identifier.
	Branch               string               `json:"branch,omitempty"`                 // Branch is the git branch for this row.
	CurrentSnapshot      int64                `json:"current_snapshot,omitempty"`       // CurrentSnapshot is the activated snapshot number.
	IngestSnapshot       int64                `json:"ingest_snapshot,omitempty"`        // IngestSnapshot is the latest structural snapshot.
	LLMCostSummary       *core.LLMCostSummary `json:"llm_cost_summary,omitempty"`       // LLMCostSummary is the decoded latest-run and lineage cost rollup.
	LatestTag            string               `json:"latest_tag,omitempty"`             // LatestTag is the latest reachable git tag.
	LatestRelease        string               `json:"latest_release,omitempty"`         // LatestRelease is the latest GitHub release tag.
	SourceURL            string               `json:"source_url,omitempty"`             // SourceURL is the canonical source URL when known.
	ArtifactSubpath      string               `json:"artifact_subpath,omitempty"`       // ArtifactSubpath is the artifact path relative to the source root.
	TargetCommit         string               `json:"target_commit,omitempty"`          // TargetCommit is the currently targeted commit hash.
	LastProcessedCommit  string               `json:"last_processed_commit,omitempty"`  // LastProcessedCommit is the last activated commit hash.
	LastProcessedTag     string               `json:"last_processed_tag,omitempty"`     // LastProcessedTag is the last activated tag, when applicable.
	LastStructuralCommit string               `json:"last_structural_commit,omitempty"` // LastStructuralCommit is the latest structurally ingested commit.
	ModuleVersion        string               `json:"module_version,omitempty"`         // ModuleVersion is the module version observed at ingest time.
	GitDescribe          string               `json:"git_describe,omitempty"`           // GitDescribe is the git describe output observed at ingest time.
	UpdatePolicy         string               `json:"update_policy,omitempty"`          // UpdatePolicy is the stored policy JSON blob, when present.
	EnrichmentMode       string               `json:"enrichment_mode,omitempty"`        // EnrichmentMode reports structural_only|embeddings_only|full_enrichment.
	EnrichmentStatus     string               `json:"enrichment_status,omitempty"`      // EnrichmentStatus reports latest enrichment lifecycle state.
	SummaryAvailable     bool                 `json:"summary_available,omitempty"`      // SummaryAvailable reports whether summaries are available.
	ProcessedAt          string               `json:"processed_at,omitempty"`           // ProcessedAt is the latest ingest timestamp.
	Source               string               `json:"source"`                           // Source identifies the query source backing this row.
}

// repoListMetadataRow captures one raw artifact.Metadata row before CLI-side normalization.
type repoListMetadataRow struct {
	ArtifactRef          string `json:"artifact_ref"`
	Branch               string `json:"branch,omitempty"`
	CurrentSnapshot      int64  `json:"current_snapshot,omitempty"`
	IngestSnapshot       int64  `json:"ingest_snapshot,omitempty"`
	LLMCostSummary       string `json:"llm_cost_summary,omitempty"`
	LatestTag            string `json:"latest_tag,omitempty"`
	LatestRelease        string `json:"latest_release,omitempty"`
	SourceURL            string `json:"source_url,omitempty"`
	ArtifactSubpath      string `json:"artifact_subpath,omitempty"`
	TargetCommit         string `json:"target_commit,omitempty"`
	LastProcessedCommit  string `json:"last_processed_commit,omitempty"`
	LastProcessedTag     string `json:"last_processed_tag,omitempty"`
	LastStructuralCommit string `json:"last_structural_commit,omitempty"`
	ModuleVersion        string `json:"module_version,omitempty"`
	GitDescribe          string `json:"git_describe,omitempty"`
	UpdatePolicy         string `json:"update_policy,omitempty"`
	EnrichmentMode       string `json:"enrichment_mode,omitempty"`
	EnrichmentStatus     string `json:"enrichment_status,omitempty"`
	SummaryAvailable     bool   `json:"summary_available,omitempty"`
	ProcessedAt          string `json:"processed_at,omitempty"`
}

// queryRepoMetadataRows loads artifact metadata rows for a caller-provided query and decodes them into list items.
func queryRepoMetadataRows(ctx context.Context, storage ports.StoragePort, query string) ([]repoListItem, error) {
	if storage == nil {
		return nil, fmt.Errorf("storage is nil")
	}
	raw, err := storage.Query(ctx, query, nil)
	if err != nil {
		return nil, err
	}
	return decodeRepoListMetadata(raw)
}

// handleRepoList returns a deterministic list of artifact refs in the selected graph.
func (s *mcpServer) handleRepoList(ctx context.Context, req mcp.CallToolRequest) (*mcp.CallToolResult, error) {
	if s == nil {
		return toolError(fmt.Errorf("mcp server is nil"))
	}
	var args repoListArgs
	if err := req.BindArguments(&args); err != nil {
		return toolError(fmt.Errorf("parse arguments: %w", err))
	}
	limit, err := normalizeLimit(args.Limit, 50, 200)
	if err != nil {
		return toolError(err)
	}
	graph, err := s.registry.selectGraph(args.GraphRef)
	if err != nil {
		return toolError(err)
	}
	storage, err := graph.requireDgraphStorage()
	if err != nil {
		return toolError(err)
	}

	repos, err := queryRepoMetadataRows(ctx, storage, buildRepoListMetadataQuery(limit))
	if err != nil {
		return toolError(err)
	}
	source := "artifact.Metadata"
	if len(repos) == 0 {
		projectsRaw, fallbackErr := storage.Query(ctx, buildRepoListProjectFallbackQuery(limit), nil)
		if fallbackErr != nil {
			return toolError(fallbackErr)
		}
		repos, err = decodeRepoListProjectFallback(projectsRaw)
		if err != nil {
			return toolError(err)
		}
		source = "code.Project"
	}
	sort.Slice(repos, func(i, j int) bool {
		if repos[i].ArtifactRef != repos[j].ArtifactRef {
			return repos[i].ArtifactRef < repos[j].ArtifactRef
		}
		if repos[i].Branch != repos[j].Branch {
			return repos[i].Branch < repos[j].Branch
		}
		return repos[i].Source < repos[j].Source
	})
	if len(repos) > limit {
		repos = append([]repoListItem{}, repos[:limit]...)
	}
	response := map[string]any{
		"graph_ref": graph.name,
		"count":     len(repos),
		"source":    source,
		"artifacts": repos,
	}
	return toolResult(response)
}

// handleRunList returns aggregated historical run rows from the durable llm.Call ledger.
func (s *mcpServer) handleRunList(ctx context.Context, req mcp.CallToolRequest) (*mcp.CallToolResult, error) {
	if s == nil {
		return toolError(fmt.Errorf("mcp server is nil"))
	}
	var args runListArgs
	if err := req.BindArguments(&args); err != nil {
		return toolError(fmt.Errorf("parse arguments: %w", err))
	}
	limit, err := normalizeLimit(args.Limit, defaultHistoryRunLimit, maxHistoryRunLimit)
	if err != nil {
		return toolError(err)
	}
	repoRef, err := parseScopedRepoRef(args.ArtifactRef, args.Branch)
	if err != nil {
		return toolError(err)
	}
	graph, err := s.registry.selectGraph(args.GraphRef)
	if err != nil {
		return toolError(err)
	}
	repoRef, err = s.resolveScopedRepoRef(ctx, graph, repoRef)
	if err != nil {
		return toolError(err)
	}
	storage, err := graph.requireDgraphStorage()
	if err != nil {
		return toolError(err)
	}
	rows, err := loadRunHistoryRows(ctx, storage, repoRef, "", limit)
	if err != nil {
		return toolError(err)
	}
	runs := summarizeRunHistoryRows(rows, limit)
	return toolResult(map[string]any{
		"graph_ref": graph.name,
		"count":     len(runs),
		"runs":      runs,
	})
}

// handleRunGet returns one historical run plus durable call detail rows.
func (s *mcpServer) handleRunGet(ctx context.Context, req mcp.CallToolRequest) (*mcp.CallToolResult, error) {
	if s == nil {
		return toolError(fmt.Errorf("mcp server is nil"))
	}
	var args runGetArgs
	if err := req.BindArguments(&args); err != nil {
		return toolError(fmt.Errorf("parse arguments: %w", err))
	}
	runID := strings.TrimSpace(args.RunID)
	if runID == "" {
		return toolError(fmt.Errorf("run_id is required"))
	}
	repoRef, err := parseScopedRepoRef(args.ArtifactRef, args.Branch)
	if err != nil {
		return toolError(err)
	}
	graph, err := s.registry.selectGraph(args.GraphRef)
	if err != nil {
		return toolError(err)
	}
	repoRef, err = s.resolveScopedRepoRef(ctx, graph, repoRef)
	if err != nil {
		return toolError(err)
	}
	storage, err := graph.requireDgraphStorage()
	if err != nil {
		return toolError(err)
	}
	rows, err := loadRunHistoryRows(ctx, storage, repoRef, runID, 1)
	if err != nil {
		return toolError(err)
	}
	runs := summarizeRunHistoryRows(rows, 0)
	if len(runs) == 0 {
		if repoRef.ArtifactID != "" {
			return toolError(fmt.Errorf("run %s not found for %s", runID, repoRef.String()))
		}
		return toolError(fmt.Errorf("run %s not found", runID))
	}
	if len(runs) == 1 {
		return toolResult(map[string]any{
			"graph_ref": graph.name,
			"run":       runs[0],
		})
	}
	return toolResult(map[string]any{
		"graph_ref": graph.name,
		"count":     len(runs),
		"runs":      runs,
	})
}

// decodeRepoListMetadata parses artifact.Metadata query responses into list rows.
func decodeRepoListMetadata(raw []byte) ([]repoListItem, error) {
	type payload struct {
		Repos []repoListMetadataRow `json:"repos"`
		Data  struct {
			Repos []repoListMetadataRow `json:"repos"`
		} `json:"data"`
		Errors []struct {
			Message string `json:"message"`
		} `json:"errors"`
	}
	var decoded payload
	if len(raw) == 0 {
		return nil, nil
	}
	if err := json.Unmarshal(raw, &decoded); err != nil {
		return nil, fmt.Errorf("decode artifact metadata list response: %w", err)
	}
	if len(decoded.Errors) > 0 {
		return nil, fmt.Errorf("artifact metadata list query error: %s", strings.TrimSpace(decoded.Errors[0].Message))
	}
	rows := decoded.Repos
	if len(rows) == 0 && len(decoded.Data.Repos) > 0 {
		rows = decoded.Data.Repos
	}
	deduped := make([]repoListItem, 0, len(rows))
	seen := map[string]struct{}{}
	for _, repo := range rows {
		artifactRef := strings.TrimSpace(repo.ArtifactRef)
		if artifactRef == "" {
			continue
		}
		repo.Branch = strings.TrimSpace(repo.Branch)
		key := artifactBranchKey(artifactRef, repo.Branch)
		if _, exists := seen[key]; exists {
			continue
		}
		item := repoListItem{
			ArtifactRef:          artifactRef,
			Branch:               repo.Branch,
			CurrentSnapshot:      repo.CurrentSnapshot,
			IngestSnapshot:       repo.IngestSnapshot,
			LatestTag:            repo.LatestTag,
			LatestRelease:        repo.LatestRelease,
			SourceURL:            repo.SourceURL,
			ArtifactSubpath:      repo.ArtifactSubpath,
			TargetCommit:         repo.TargetCommit,
			LastProcessedCommit:  repo.LastProcessedCommit,
			LastProcessedTag:     repo.LastProcessedTag,
			LastStructuralCommit: repo.LastStructuralCommit,
			ModuleVersion:        repo.ModuleVersion,
			GitDescribe:          repo.GitDescribe,
			UpdatePolicy:         repo.UpdatePolicy,
			EnrichmentMode:       repo.EnrichmentMode,
			EnrichmentStatus:     repo.EnrichmentStatus,
			SummaryAvailable:     repo.SummaryAvailable,
			ProcessedAt:          repo.ProcessedAt,
			Source:               "artifact.Metadata",
		}
		if strings.TrimSpace(repo.LLMCostSummary) != "" {
			summary, err := decodeStoredLLMCostSummary(repo.LLMCostSummary)
			if err != nil {
				return nil, fmt.Errorf("decode llm cost summary for %s: %w", artifactRef, err)
			}
			item.LLMCostSummary = summary
		}
		deduped = append(deduped, item)
		seen[key] = struct{}{}
	}
	return deduped, nil
}

// decodeStoredLLMCostSummary parses one stored metadata rollup into a structured value.
func decodeStoredLLMCostSummary(raw string) (*core.LLMCostSummary, error) {
	raw = strings.TrimSpace(raw)
	if raw == "" {
		return nil, nil
	}
	summary := &core.LLMCostSummary{}
	if err := json.Unmarshal([]byte(raw), summary); err != nil {
		return nil, err
	}
	if summary.IsZero() {
		return nil, nil
	}
	return summary, nil
}

// normalizeRepoMetadataItem converts stored artifact metadata into one stable MCP response object.
func normalizeRepoMetadataItem(metadata core.ArtifactMetadata) (repoMetadataItem, error) {
	item := repoMetadataItem{
		ArtifactRef:          metadata.ArtifactRef.String(),
		Branch:               strings.TrimSpace(metadata.ArtifactRef.Branch),
		CurrentSnapshot:      metadata.CurrentSnapshot,
		IngestSnapshot:       metadata.IngestSnapshot,
		SourceURL:            strings.TrimSpace(metadata.SourceURL),
		ArtifactSubpath:      strings.TrimSpace(metadata.ArtifactSubpath),
		TargetCommit:         strings.TrimSpace(metadata.TargetCommit),
		LastProcessedCommit:  strings.TrimSpace(metadata.LastProcessedCommit),
		LastProcessedTag:     strings.TrimSpace(metadata.LastProcessedTag),
		LastStructuralCommit: strings.TrimSpace(metadata.LastStructuralCommit),
		LastEmbeddingCommit:  strings.TrimSpace(metadata.LastEmbeddingCommit),
		LastEnrichmentCommit: strings.TrimSpace(metadata.LastEnrichmentCommit),
		LatestTag:            strings.TrimSpace(metadata.LatestTag),
		LatestRelease:        strings.TrimSpace(metadata.LatestRelease),
		ModuleVersion:        strings.TrimSpace(metadata.ModuleVersion),
		GitDescribe:          strings.TrimSpace(metadata.GitDescribe),
		EnrichmentMode:       strings.TrimSpace(metadata.EnrichmentMode),
		SummaryAvailable:     metadata.SummaryAvailable,
		EmbeddingMode:        strings.TrimSpace(metadata.EmbeddingMode),
		EnrichmentStatus:     strings.TrimSpace(string(metadata.EnrichmentStatus)),
		EnrichmentError:      strings.TrimSpace(metadata.EnrichmentError),
		EnrichmentModels:     strings.TrimSpace(metadata.EnrichmentModels),
		EmbeddingModel:       strings.TrimSpace(metadata.EmbeddingModel),
	}
	if !metadata.EnrichmentStartedAt.IsZero() {
		item.EnrichmentStartedAt = metadata.EnrichmentStartedAt.UTC().Format(time.RFC3339Nano)
	}
	if !metadata.EnrichmentEndedAt.IsZero() {
		item.EnrichmentEndedAt = metadata.EnrichmentEndedAt.UTC().Format(time.RFC3339Nano)
	}
	if !metadata.ProcessedAt.IsZero() {
		item.ProcessedAt = metadata.ProcessedAt.UTC().Format(time.RFC3339Nano)
	}
	if strings.TrimSpace(metadata.LLMCostSummary) != "" {
		summary, err := decodeStoredLLMCostSummary(metadata.LLMCostSummary)
		if err != nil {
			return repoMetadataItem{}, fmt.Errorf("decode llm cost summary for %s: %w", metadata.ArtifactRef.String(), err)
		}
		item.LLMCostSummary = summary
	}
	return item, nil
}

// normalizeRepoOverviewPayload rewrites overview metadata so encoded cost rollups
// are returned as structured JSON instead of a nested JSON string.
func normalizeRepoOverviewPayload(raw []byte) ([]byte, error) {
	if len(raw) == 0 {
		return raw, nil
	}
	var payload map[string]any
	if err := json.Unmarshal(raw, &payload); err != nil {
		return nil, fmt.Errorf("decode artifact overview response: %w", err)
	}
	if err := normalizeRepoOverviewPayloadMap(payload); err != nil {
		return nil, err
	}
	normalized, err := json.Marshal(payload)
	if err != nil {
		return nil, fmt.Errorf("marshal artifact overview response: %w", err)
	}
	return normalized, nil
}

// normalizeRepoOverviewPayloadMap updates top-level and nested data payloads in place.
func normalizeRepoOverviewPayloadMap(payload map[string]any) error {
	if len(payload) == 0 {
		return nil
	}
	if err := normalizeRepoOverviewMetadataRows(payload); err != nil {
		return err
	}
	if nested, ok := payload["data"].(map[string]any); ok {
		if err := normalizeRepoOverviewMetadataRows(nested); err != nil {
			return err
		}
	}
	return nil
}

// normalizeRepoOverviewMetadataRows upgrades overview metadata rows with decoded cost summaries.
func normalizeRepoOverviewMetadataRows(container map[string]any) error {
	rows, ok := container["metadata"].([]any)
	if !ok {
		return nil
	}
	for _, rowValue := range rows {
		row, ok := rowValue.(map[string]any)
		if !ok {
			continue
		}
		rawSummary, ok := row["llm_cost_summary"].(string)
		if !ok || strings.TrimSpace(rawSummary) == "" {
			continue
		}
		summary, err := decodeStoredLLMCostSummary(rawSummary)
		if err != nil {
			return fmt.Errorf("decode artifact overview llm cost summary: %w", err)
		}
		if summary == nil {
			delete(row, "llm_cost_summary")
			continue
		}
		row["llm_cost_summary"] = summary
	}
	return nil
}

// decodeRepoListProjectFallback parses code.Project fallback query responses into list rows.
func decodeRepoListProjectFallback(raw []byte) ([]repoListItem, error) {
	type projectRow struct {
		ArtifactRef string `json:"artifact_ref"`
		Branch      string `json:"branch"`
	}
	type payload struct {
		Projects []projectRow `json:"projects"`
		Data     struct {
			Projects []projectRow `json:"projects"`
		} `json:"data"`
		Errors []struct {
			Message string `json:"message"`
		} `json:"errors"`
	}
	var decoded payload
	if len(raw) == 0 {
		return nil, nil
	}
	if err := json.Unmarshal(raw, &decoded); err != nil {
		return nil, fmt.Errorf("decode project fallback list response: %w", err)
	}
	if len(decoded.Errors) > 0 {
		return nil, fmt.Errorf("project fallback list query error: %s", strings.TrimSpace(decoded.Errors[0].Message))
	}
	rows := decoded.Projects
	if len(rows) == 0 && len(decoded.Data.Projects) > 0 {
		rows = decoded.Data.Projects
	}
	repos := make([]repoListItem, 0, len(rows))
	seen := map[string]struct{}{}
	for _, row := range rows {
		repoRef := strings.TrimSpace(row.ArtifactRef)
		if repoRef == "" {
			continue
		}
		branch := strings.TrimSpace(row.Branch)
		key := artifactBranchKey(repoRef, branch)
		if _, exists := seen[key]; exists {
			continue
		}
		repos = append(repos, repoListItem{
			ArtifactRef: repoRef,
			Branch:      branch,
			Source:      "code.Project",
		})
		seen[key] = struct{}{}
	}
	return repos, nil
}

// handleSearch runs hybrid search across keyword/vector signals.
func (s *mcpServer) handleSearch(ctx context.Context, req mcp.CallToolRequest) (*mcp.CallToolResult, error) {
	if s == nil {
		return toolError(fmt.Errorf("mcp server is nil"))
	}
	var args searchArgs
	if err := req.BindArguments(&args); err != nil {
		return toolError(fmt.Errorf("parse arguments: %w", err))
	}
	limit, err := normalizeLimit(args.Limit, 10, 50)
	if err != nil {
		return toolError(err)
	}
	graph, err := s.registry.selectGraph(args.GraphRef)
	if err != nil {
		return toolError(err)
	}
	storage, err := graph.requireDgraphStorage()
	if err != nil {
		return toolError(err)
	}
	repoRef, err := parseScopedRepoRef(args.ArtifactRef, args.Branch)
	if err != nil {
		return toolError(err)
	}
	repoRef, err = s.resolveScopedRepoRef(ctx, graph, repoRef)
	if err != nil {
		return toolError(err)
	}
	nodeType := normalizeNodeType(args.NodeType, "block")
	searchTypes, err := normalizeSearchTypes(args.SearchTypes, args.Query, args.QueryText, args.Vector)
	if err != nil {
		return toolError(err)
	}
	visibilityMode := effectiveSearchVisibilityMode(args.VisibilityMode, args.TestMode)
	testMode := normalizeSearchTestMode(args.TestMode)
	internalMode := normalizeSearchInternalMode(args.InternalMode)
	idSearchMode := normalizeSearchIDMode(args.IDSearchMode)
	vectorField := ""
	if containsString(searchTypes, string(searchSourceVector)) {
		vectorField = normalizeEmbeddingField(args.Field)
		if vectorField == "" {
			return toolError(fmt.Errorf("field must be summary, content, or docstring"))
		}
	}

	var hits []searchHit
	responses := map[string]json.RawMessage{}
	meta := searchResponseMeta{
		Sources:        searchTypes,
		Limit:          limit,
		NodeType:       nodeType,
		VisibilityMode: visibilityMode,
		TestMode:       testMode,
		InternalMode:   internalMode,
		IDSearchMode:   idSearchMode,
	}
	if repoRef.ArtifactID != "" {
		meta.ArtifactRef = repoRef.ArtifactID
		meta.Branch = repoRef.Branch
	}
	snapshot := args.Snapshot
	if snapshot <= 0 {
		snapshot, err = loadActiveSnapshot(ctx, storage, repoRef)
		if err != nil {
			return toolError(err)
		}
	}
	meta.Snapshot = snapshot

	for _, searchType := range searchTypes {
		switch searchType {
		case string(searchSourceKeyword):
			exec, err := s.executeKeywordSearch(ctx, graph, storage, repoRef, snapshot, args.Query, args.Fields, visibilityMode, testMode, internalMode, idSearchMode, nodeType, limit)
			if err != nil {
				return toolError(err)
			}
			hits = append(hits, exec.Hits...)
			meta.KeywordFields = exec.KeywordFields
			responses[string(searchSourceKeyword)] = exec.Raw
		case string(searchSourceVector):
			exec, err := s.executeVectorSearch(ctx, graph, storage, repoRef, snapshot, vectorField, args.Vector, args.QueryText, args.EmbeddingModel, visibilityMode, testMode, internalMode, nodeType, limit)
			if err != nil {
				return toolError(err)
			}
			hits = append(hits, exec.Hits...)
			meta.VectorField = exec.VectorField
			responses[string(searchSourceVector)] = exec.Raw
		default:
			return toolError(fmt.Errorf("unknown search_type %q", searchType))
		}
	}
	results, deduped := mergeSearchHits(hits, limit)
	meta.Deduped = deduped
	return toolResult(searchEnvelope{
		GraphRef:  graph.name,
		Results:   results,
		Search:    meta,
		Responses: responses,
	})
}

// handleKeywordSearch runs keyword search against indexed fields.
func (s *mcpServer) handleKeywordSearch(ctx context.Context, req mcp.CallToolRequest) (*mcp.CallToolResult, error) {
	if s == nil {
		return toolError(fmt.Errorf("mcp server is nil"))
	}
	var args keywordSearchArgs
	if err := req.BindArguments(&args); err != nil {
		return toolError(fmt.Errorf("parse arguments: %w", err))
	}
	limit, err := normalizeLimit(args.Limit, 10, 50)
	if err != nil {
		return toolError(err)
	}
	graph, err := s.registry.selectGraph(args.GraphRef)
	if err != nil {
		return toolError(err)
	}
	storage, err := graph.requireDgraphStorage()
	if err != nil {
		return toolError(err)
	}
	repoRef, err := parseScopedRepoRef(args.ArtifactRef, args.Branch)
	if err != nil {
		return toolError(err)
	}
	repoRef, err = s.resolveScopedRepoRef(ctx, graph, repoRef)
	if err != nil {
		return toolError(err)
	}
	snapshot := args.Snapshot
	if snapshot <= 0 {
		snapshot, err = loadActiveSnapshot(ctx, storage, repoRef)
		if err != nil {
			return toolError(err)
		}
	}
	nodeType := normalizeNodeType(args.NodeType, "block")
	visibilityMode := effectiveSearchVisibilityMode(args.VisibilityMode, args.TestMode)
	testMode := normalizeSearchTestMode(args.TestMode)
	internalMode := normalizeSearchInternalMode(args.InternalMode)
	idSearchMode := normalizeSearchIDMode(args.IDSearchMode)
	exec, err := s.executeKeywordSearch(ctx, graph, storage, repoRef, snapshot, args.Query, args.Fields, visibilityMode, testMode, internalMode, idSearchMode, nodeType, limit)
	if err != nil {
		return toolError(err)
	}
	results, deduped := mergeSearchHits(exec.Hits, limit)
	meta := searchResponseMeta{
		Sources:        []string{string(exec.Source)},
		Limit:          limit,
		NodeType:       nodeType,
		VisibilityMode: visibilityMode,
		TestMode:       testMode,
		InternalMode:   internalMode,
		IDSearchMode:   idSearchMode,
		KeywordFields:  exec.KeywordFields,
		Snapshot:       snapshot,
		Deduped:        deduped,
	}
	if repoRef.ArtifactID != "" {
		meta.ArtifactRef = repoRef.ArtifactID
		meta.Branch = repoRef.Branch
	}
	return toolResult(searchEnvelope{
		GraphRef: graph.name,
		Results:  results,
		Search:   meta,
		Response: exec.Raw,
	})
}

// handleVectorSearch runs vector similarity search.
func (s *mcpServer) handleVectorSearch(ctx context.Context, req mcp.CallToolRequest) (*mcp.CallToolResult, error) {
	if s == nil {
		return toolError(fmt.Errorf("mcp server is nil"))
	}
	var args vectorSearchArgs
	if err := req.BindArguments(&args); err != nil {
		return toolError(fmt.Errorf("parse arguments: %w", err))
	}
	limit, err := normalizeLimit(args.Limit, 10, 50)
	if err != nil {
		return toolError(err)
	}
	graph, err := s.registry.selectGraph(args.GraphRef)
	if err != nil {
		return toolError(err)
	}
	storage, err := graph.requireDgraphStorage()
	if err != nil {
		return toolError(err)
	}
	repoRef, err := parseScopedRepoRef(args.ArtifactRef, args.Branch)
	if err != nil {
		return toolError(err)
	}
	repoRef, err = s.resolveScopedRepoRef(ctx, graph, repoRef)
	if err != nil {
		return toolError(err)
	}
	snapshot := args.Snapshot
	if snapshot <= 0 {
		snapshot, err = loadActiveSnapshot(ctx, storage, repoRef)
		if err != nil {
			return toolError(err)
		}
	}
	field := normalizeEmbeddingField(args.Field)
	if field == "" {
		return toolError(fmt.Errorf("field must be summary, content, or docstring"))
	}
	nodeType := normalizeNodeType(args.NodeType, "block")
	visibilityMode := effectiveSearchVisibilityMode(args.VisibilityMode, args.TestMode)
	testMode := normalizeSearchTestMode(args.TestMode)
	internalMode := normalizeSearchInternalMode(args.InternalMode)
	exec, err := s.executeVectorSearch(ctx, graph, storage, repoRef, snapshot, field, args.Vector, args.QueryText, args.EmbeddingModel, visibilityMode, testMode, internalMode, nodeType, limit)
	if err != nil {
		return toolError(err)
	}
	results, deduped := mergeSearchHits(exec.Hits, limit)
	meta := searchResponseMeta{
		Sources:        []string{string(exec.Source)},
		Limit:          limit,
		NodeType:       nodeType,
		VisibilityMode: visibilityMode,
		TestMode:       testMode,
		InternalMode:   internalMode,
		Snapshot:       snapshot,
		VectorField:    exec.VectorField,
		Deduped:        deduped,
	}
	if repoRef.ArtifactID != "" {
		meta.ArtifactRef = repoRef.ArtifactID
		meta.Branch = repoRef.Branch
	}
	return toolResult(searchEnvelope{
		GraphRef: graph.name,
		Results:  results,
		Search:   meta,
		Response: exec.Raw,
	})
}

// handleFindReferences returns inbound/outbound references.
func (s *mcpServer) handleFindReferences(ctx context.Context, req mcp.CallToolRequest) (*mcp.CallToolResult, error) {
	if s == nil {
		return toolError(fmt.Errorf("mcp server is nil"))
	}
	var args findReferencesArgs
	if err := req.BindArguments(&args); err != nil {
		return toolError(fmt.Errorf("parse arguments: %w", err))
	}
	nodeID := strings.TrimSpace(args.NodeID)
	if nodeID == "" {
		return toolError(fmt.Errorf("node_id is required"))
	}
	limit, err := normalizeLimit(args.Limit, 20, 50)
	if err != nil {
		return toolError(err)
	}
	nodeType := normalizeNodeType(args.NodeType, "block")
	switch nodeType {
	case "block", "package":
	default:
		return toolError(fmt.Errorf("unknown node_type %q", nodeType))
	}
	direction := normalizeDirection(args.Direction, "inbound")
	switch direction {
	case "inbound", "outbound":
	default:
		return toolError(fmt.Errorf("unknown direction %q", direction))
	}
	graph, err := s.registry.selectGraph(args.GraphRef)
	if err != nil {
		return toolError(err)
	}
	repoRef, err := parseScopedRepoRef(args.ArtifactRef, args.Branch)
	if err != nil {
		return toolError(err)
	}
	repoRef, err = s.resolveScopedRepoRef(ctx, graph, repoRef)
	if err != nil {
		return toolError(err)
	}
	storage, err := graph.requireDgraphStorage()
	if err != nil {
		return toolError(err)
	}
	metadata, exists, err := graph.loadRepoMetadata(ctx, repoRef)
	if err != nil {
		return toolError(err)
	}
	if !exists {
		return toolError(fmt.Errorf("artifact metadata not found for %s", repoRef.String()))
	}
	snapshot := activeSnapshotForMetadata(metadata)
	if args.Snapshot > 0 {
		snapshot = args.Snapshot
	}
	edge := referenceEdge(nodeType)
	inbound := direction == "inbound"
	traversalScope := normalizeTraversalScope(args.TraversalScope, defaultReferenceTraversalScope(nodeType, direction))
	traversal := logicalTraversalScope{
		storage:   storage,
		repoRef:   repoRef,
		sourceID:  metadata.SourceID,
		snapshot:  snapshot,
		scope:     traversalScope,
		rootScope: rootNodeFilter(repoRef, snapshot),
	}
	raw, err := traversal.findReferencesPayload(ctx, nodeID, edge, inbound, limit)
	if err != nil {
		return toolError(err)
	}
	root, results, dedupe, err := flattenFindReferences(raw)
	if err != nil {
		return toolError(err)
	}
	return toolResult(map[string]any{
		"graph_ref": graph.name,
		"root":      root,
		"results":   results,
		"dedupe":    dedupe,
		"response":  json.RawMessage(raw),
	})
}

// handleGraphNav runs a bounded recurse traversal.
func (s *mcpServer) handleGraphNav(ctx context.Context, req mcp.CallToolRequest) (*mcp.CallToolResult, error) {
	if s == nil {
		return toolError(fmt.Errorf("mcp server is nil"))
	}
	var args graphNavArgs
	if err := req.BindArguments(&args); err != nil {
		return toolError(fmt.Errorf("parse arguments: %w", err))
	}
	nodeID := strings.TrimSpace(args.NodeID)
	if nodeID == "" {
		return toolError(fmt.Errorf("node_id is required"))
	}
	limit, err := normalizeLimit(args.Limit, 1, 50)
	if err != nil {
		return toolError(err)
	}
	depth, err := normalizeLimit(args.Depth, 1, s.guard.maxRecurseDepth)
	if err != nil {
		return toolError(err)
	}
	graph, err := s.registry.selectGraph(args.GraphRef)
	if err != nil {
		return toolError(err)
	}
	repoRef, err := parseScopedRepoRef(args.ArtifactRef, args.Branch)
	if err != nil {
		return toolError(err)
	}
	repoRef, err = s.resolveScopedRepoRef(ctx, graph, repoRef)
	if err != nil {
		return toolError(err)
	}
	storage, err := graph.requireDgraphStorage()
	if err != nil {
		return toolError(err)
	}
	metadata, exists, err := graph.loadRepoMetadata(ctx, repoRef)
	if err != nil {
		return toolError(err)
	}
	if !exists {
		return toolError(fmt.Errorf("artifact metadata not found for %s", repoRef.String()))
	}
	edge, err := normalizeNavEdge(args.Edge)
	if err != nil {
		return toolError(err)
	}
	snapshot := activeSnapshotForMetadata(metadata)
	if args.Snapshot > 0 {
		snapshot = args.Snapshot
	}
	direction := normalizeDirection(args.Direction, "outbound")
	switch direction {
	case "inbound", "outbound":
	default:
		return toolError(fmt.Errorf("unknown direction %q", direction))
	}
	inbound := direction == "inbound"
	traversalScope := normalizeTraversalScope(args.TraversalScope, traversalScopeArtifact)
	traversal := logicalTraversalScope{
		storage:   storage,
		repoRef:   repoRef,
		sourceID:  metadata.SourceID,
		snapshot:  snapshot,
		scope:     traversalScope,
		rootScope: rootNodeFilter(repoRef, snapshot),
	}
	raw, err := traversal.graphNavPayload(ctx, nodeID, edge, inbound, limit, depth)
	if err != nil {
		return toolError(err)
	}
	edgeField := edge
	if inbound {
		edgeField = "~" + edge
	}
	results, dedupe, err := dedupeGraphNav(raw, edgeField)
	if err != nil {
		return toolError(err)
	}
	return toolResult(map[string]any{
		"graph_ref": graph.name,
		"response":  json.RawMessage(raw),
		"results":   results,
		"dedupe":    dedupe,
	})
}

// handleNodeFull expands a node with all predicates.
func (s *mcpServer) handleNodeFull(ctx context.Context, req mcp.CallToolRequest) (*mcp.CallToolResult, error) {
	if s == nil {
		return toolError(fmt.Errorf("mcp server is nil"))
	}
	var args nodeFullArgs
	if err := req.BindArguments(&args); err != nil {
		return toolError(fmt.Errorf("parse arguments: %w", err))
	}
	nodeID := strings.TrimSpace(args.NodeID)
	if nodeID == "" {
		return toolError(fmt.Errorf("node_id is required"))
	}
	limit, err := normalizeLimit(args.Limit, 25, 50)
	if err != nil {
		return toolError(err)
	}
	graph, err := s.registry.selectGraph(args.GraphRef)
	if err != nil {
		return toolError(err)
	}
	repoRef, err := parseScopedRepoRef(args.ArtifactRef, args.Branch)
	if err != nil {
		return toolError(err)
	}
	repoRef, err = s.resolveScopedRepoRef(ctx, graph, repoRef)
	if err != nil {
		return toolError(err)
	}
	storage, err := graph.requireDgraphStorage()
	if err != nil {
		return toolError(err)
	}
	metadata, exists, err := graph.loadRepoMetadata(ctx, repoRef)
	if err != nil {
		return toolError(err)
	}
	if !exists {
		return toolError(fmt.Errorf("artifact metadata not found for %s", repoRef.String()))
	}
	snapshot := activeSnapshotForMetadata(metadata)
	if args.Snapshot > 0 {
		snapshot = args.Snapshot
	}
	detailMode := normalizeNodeFullDetailMode(args.DetailMode)
	traversalScope := normalizeTraversalScope(args.TraversalScope, traversalScopeArtifact)
	traversal := logicalTraversalScope{
		storage:   storage,
		repoRef:   repoRef,
		sourceID:  metadata.SourceID,
		snapshot:  snapshot,
		scope:     traversalScope,
		rootScope: rootNodeFilter(repoRef, snapshot),
	}
	raw, err := traversal.nodeFullPayload(ctx, nodeID, limit)
	if err != nil {
		return toolError(err)
	}
	filtered := raw
	if detailMode != nodeFullDetailModeRaw {
		filtered, err = redactNodeFullResponse(raw, metadata)
		if err != nil {
			return toolError(err)
		}
	}
	return toolResult(map[string]any{
		"graph_ref":   graph.name,
		"detail_mode": detailMode,
		"response":    json.RawMessage(filtered),
	})
}

// redactNodeFullResponse strips summary and embedding fields that are unavailable.
func redactNodeFullResponse(raw []byte, metadata core.ArtifactMetadata) ([]byte, error) {
	if len(raw) == 0 {
		return raw, nil
	}
	var payload map[string]any
	if err := json.Unmarshal(raw, &payload); err != nil {
		return nil, fmt.Errorf("decode node_full response: %w", err)
	}
	data := payload
	if nested, ok := payload["data"].(map[string]any); ok {
		data = nested
	}
	nodes, ok := data["node"].([]any)
	if !ok {
		return raw, nil
	}
	for _, node := range nodes {
		fields, ok := node.(map[string]any)
		if !ok {
			continue
		}
		if !metadata.SummaryAvailable {
			for _, field := range []string{"summary", "summary_context_ids", "docstring_accuracy", "docstring_completeness", "important_comments", "important_comment_types"} {
				delete(fields, field)
			}
		}
		annotateEmbeddingField(fields, "summary_embedding", metadata.EmbeddingMode == core.EmbeddingModeSummaryContentDocstring)
		annotateEmbeddingField(fields, "content_embedding", metadata.EmbeddingMode == core.EmbeddingModeSummaryContentDocstring || metadata.EmbeddingMode == core.EmbeddingModeContentDocstring)
		annotateEmbeddingField(fields, "docstring_embedding", metadata.EmbeddingMode == core.EmbeddingModeSummaryContentDocstring || metadata.EmbeddingMode == core.EmbeddingModeContentDocstring)
	}
	filtered, err := json.Marshal(payload)
	if err != nil {
		return nil, fmt.Errorf("encode node_full response: %w", err)
	}
	return filtered, nil
}

// annotateEmbeddingField replaces raw embedding vectors with presence and dimension metadata in normal detail mode.
func annotateEmbeddingField(fields map[string]any, field string, allowed bool) {
	if len(fields) == 0 {
		return
	}
	presentField := field + "_present"
	dimensionField := field + "_dimensions"
	if !allowed {
		fields[presentField] = false
		delete(fields, dimensionField)
		delete(fields, field)
		return
	}
	dimensions := embeddingDimensions(fields[field])
	fields[presentField] = dimensions > 0
	if dimensions > 0 {
		fields[dimensionField] = dimensions
	} else {
		delete(fields, dimensionField)
	}
	delete(fields, field)
}

// embeddingDimensions reports the length of one decoded embedding vector when present.
func embeddingDimensions(value any) int {
	switch typed := value.(type) {
	case []any:
		return len(typed)
	case []float32:
		return len(typed)
	case []float64:
		return len(typed)
	default:
		return 0
	}
}

// loadActiveSnapshot returns one artifact_ref snapshot for query-time interval filtering.
func loadActiveSnapshot(ctx context.Context, storage ports.StoragePort, repoRef core.ArtifactRef) (int64, error) {
	if storage == nil {
		return 0, fmt.Errorf("storage is nil")
	}
	if strings.TrimSpace(repoRef.ArtifactID) == "" {
		return 0, nil
	}
	metadata, _, err := storage.LoadArtifactMetadata(ctx, repoRef)
	if err != nil {
		return 0, err
	}
	if metadata.CurrentSnapshot > 0 {
		return metadata.CurrentSnapshot, nil
	}
	if metadata.IngestSnapshot > 0 {
		return metadata.IngestSnapshot, nil
	}
	return 0, nil
}

// handleTaskGet returns the current status for a task.
func (s *mcpServer) handleTaskGet(_ context.Context, req mcp.CallToolRequest) (*mcp.CallToolResult, error) {
	if s == nil || s.tasks == nil {
		return toolError(fmt.Errorf("task manager is not configured"))
	}
	var args taskGetArgs
	if err := req.BindArguments(&args); err != nil {
		return toolError(fmt.Errorf("parse arguments: %w", err))
	}
	id := strings.TrimSpace(args.TaskID)
	if id == "" {
		return toolError(fmt.Errorf("task_id is required"))
	}
	task, ok := s.tasks.Get(id)
	if !ok {
		return toolError(fmt.Errorf("task %q not found", id))
	}
	return toolResult(task)
}

// ensureQueryMetadata validates required summary/embedding availability.
func (s *mcpServer) ensureQueryMetadata(ctx context.Context, graph *graphTarget, repoRef core.ArtifactRef, needs queryNeeds) error {
	if graph == nil {
		return fmt.Errorf("graph target is nil")
	}
	metadata, exists, err := graph.loadRepoMetadata(ctx, repoRef)
	if err != nil {
		return err
	}
	if !exists {
		return fmt.Errorf("artifact metadata not found for %s", repoRef.String())
	}
	switch metadata.EnrichmentStatus {
	case core.EnrichmentStatusFailed:
		if strings.TrimSpace(metadata.EnrichmentError) != "" {
			return fmt.Errorf("enrichment failed for %s: %s", repoRef.String(), metadata.EnrichmentError)
		}
		return fmt.Errorf("enrichment failed for %s", repoRef.String())
	case core.EnrichmentStatusRunning:
		return fmt.Errorf("enrichment still running for %s", repoRef.String())
	case core.EnrichmentStatusSkipped:
		return fmt.Errorf("enrichment skipped for %s", repoRef.String())
	}
	if needs.Summary && !metadata.SummaryAvailable {
		return fmt.Errorf("summaries unavailable for %s (enrichment_mode=%s)", repoRef.String(), metadata.EnrichmentMode)
	}
	if needs.SummaryEmbedding && metadata.EmbeddingMode != core.EmbeddingModeSummaryContentDocstring {
		return fmt.Errorf("summary embeddings unavailable for %s (embedding_mode=%s)", repoRef.String(), metadata.EmbeddingMode)
	}
	if (needs.ContentEmbedding || needs.DocstringEmbedding) && metadata.EmbeddingMode == core.EmbeddingModeNone {
		return fmt.Errorf("embeddings unavailable for %s (embedding_mode=%s)", repoRef.String(), metadata.EmbeddingMode)
	}
	return nil
}

// ensureVectorMetadata validates embedding availability for vector search.
func (s *mcpServer) ensureVectorMetadata(ctx context.Context, graph *graphTarget, repoRef core.ArtifactRef, field string) error {
	needs := queryNeeds{}
	switch field {
	case "summary":
		needs.Summary = true
		needs.SummaryEmbedding = true
	case "content":
		needs.ContentEmbedding = true
	case "docstring":
		needs.DocstringEmbedding = true
	}
	return s.ensureQueryMetadata(ctx, graph, repoRef, needs)
}

// normalizeNodeType maps inputs to the default when empty.
func normalizeNodeType(value string, fallback string) string {
	value = strings.ToLower(strings.TrimSpace(value))
	if value == "" {
		return fallback
	}
	return value
}

// normalizeDirection maps direction inputs to a default.
func normalizeDirection(value string, fallback string) string {
	value = strings.ToLower(strings.TrimSpace(value))
	if value == "" {
		return fallback
	}
	return value
}

const (
	traversalScopeArtifact = "artifact"
	traversalScopeSource   = "source"
	traversalScopeGlobal   = "global"
)

// normalizeTraversalScope maps traversal scopes to a default.
func normalizeTraversalScope(value string, fallback string) string {
	value = strings.ToLower(strings.TrimSpace(value))
	if value == "" {
		return fallback
	}
	switch value {
	case traversalScopeArtifact, traversalScopeSource, traversalScopeGlobal:
		return value
	default:
		return fallback
	}
}

// validateSearchNodeType ensures node_type is one of the supported values.
func validateSearchNodeType(nodeType string) error {
	switch strings.ToLower(strings.TrimSpace(nodeType)) {
	case "block", "package", "project", "any":
		return nil
	default:
		return fmt.Errorf("unknown node_type %q", nodeType)
	}
}

// normalizeSearchTypes resolves requested search types or infers them.
func normalizeSearchTypes(requested []string, query string, queryText string, vector []float32) ([]string, error) {
	if len(requested) == 0 {
		types := make([]string, 0, 2)
		if strings.TrimSpace(query) != "" {
			types = append(types, string(searchSourceKeyword))
		}
		if len(vector) > 0 || strings.TrimSpace(queryText) != "" {
			types = append(types, string(searchSourceVector))
		}
		if len(types) == 0 {
			return nil, fmt.Errorf("search_types are required when query inputs are empty")
		}
		return types, nil
	}
	seen := map[string]struct{}{}
	types := make([]string, 0, len(requested))
	for _, raw := range requested {
		value := strings.ToLower(strings.TrimSpace(raw))
		switch value {
		case string(searchSourceKeyword), string(searchSourceVector):
			if _, ok := seen[value]; ok {
				continue
			}
			seen[value] = struct{}{}
			types = append(types, value)
		default:
			return nil, fmt.Errorf("unknown search_type %q", raw)
		}
	}
	if len(types) == 0 {
		return nil, fmt.Errorf("search_types are empty")
	}
	return types, nil
}

// normalizeEmbeddingField validates the vector field.
func normalizeEmbeddingField(value string) string {
	value = strings.ToLower(strings.TrimSpace(value))
	switch value {
	case "summary", "content", "docstring":
		return value
	default:
		return ""
	}
}

// embeddingPredicate maps a field to its predicate name.
func embeddingPredicate(field string) string {
	switch field {
	case "summary":
		return "summary_embedding"
	case "content":
		return "content_embedding"
	default:
		return "docstring_embedding"
	}
}

// dgraphTypeForSearch maps node type names to Dgraph types.
func dgraphTypeForSearch(nodeType string) string {
	switch nodeType {
	case "package":
		return "code.Package"
	case "project":
		return "code.Project"
	default:
		return "code.Block"
	}
}

// normalizeNavEdge validates edge aliases and returns the canonical predicate name.
func normalizeNavEdge(edge string) (string, error) {
	switch strings.ToLower(strings.TrimSpace(edge)) {
	case "contains", "code.contains":
		return "code.contains", nil
	case "depends_on", "code.depends_on":
		return "code.depends_on", nil
	case "depends_on_package", "code.depends_on_package":
		return "code.depends_on_package", nil
	case "defines_value_of", "code.defines_value_of":
		return "code.defines_value_of", nil
	default:
		return "", fmt.Errorf("unknown edge %q", edge)
	}
}

// referenceEdge resolves the predicate for reference lookups.
func referenceEdge(nodeType string) string {
	switch strings.ToLower(strings.TrimSpace(nodeType)) {
	case "package":
		return "code.depends_on_package"
	default:
		return "code.depends_on"
	}
}

// activeSnapshotForMetadata returns the best snapshot value for interval-filtered queries.
func activeSnapshotForMetadata(metadata core.ArtifactMetadata) int64 {
	if metadata.CurrentSnapshot > 0 {
		return metadata.CurrentSnapshot
	}
	if metadata.IngestSnapshot > 0 {
		return metadata.IngestSnapshot
	}
	return 0
}

// normalizeKeywordFields validates keyword search field selections and applies scope-aware defaults.
func normalizeKeywordFields(fields []string, artifactScoped bool) ([]string, error) {
	if len(fields) == 0 {
		if artifactScoped {
			return []string{"summary", "docstring", "content"}, nil
		}
		return []string{"docstring", "content"}, nil
	}
	seen := map[string]struct{}{}
	normalized := make([]string, 0, len(fields))
	for _, field := range fields {
		field = strings.ToLower(strings.TrimSpace(field))
		switch field {
		case "summary", "docstring", "content":
			if _, ok := seen[field]; ok {
				continue
			}
			seen[field] = struct{}{}
			normalized = append(normalized, field)
		default:
			return nil, fmt.Errorf("unknown field %q", field)
		}
	}
	if len(normalized) == 0 {
		return nil, fmt.Errorf("fields are empty")
	}
	return normalized, nil
}

// parseScopedRepoRef parses artifact_ref and applies an explicit branch override when provided.
func parseScopedRepoRef(repoRefValue string, branchValue string) (core.ArtifactRef, error) {
	repoRef, err := parseOptionalRepoRef(repoRefValue)
	if err != nil {
		return core.ArtifactRef{}, err
	}
	branch := strings.TrimSpace(branchValue)
	if branch == "" {
		return repoRef, nil
	}
	if repoRef.ArtifactID == "" {
		return core.ArtifactRef{}, fmt.Errorf("branch requires artifact_ref")
	}
	repoRef.Branch = branch
	return repoRef, nil
}

// resolveScopedRepoRef resolves a default branch when artifact scope omits branch.
func (s *mcpServer) resolveScopedRepoRef(ctx context.Context, graph *graphTarget, repoRef core.ArtifactRef) (core.ArtifactRef, error) {
	if repoRef.ArtifactID == "" || strings.TrimSpace(repoRef.Branch) != "" {
		return repoRef, nil
	}
	if graph == nil {
		return core.ArtifactRef{}, fmt.Errorf("graph target is nil")
	}
	storage, err := graph.requireDgraphStorage()
	if err != nil {
		return core.ArtifactRef{}, err
	}
	branch, err := resolveArtifactBranch(ctx, storage, repoRef.ArtifactID, "", "", s.logger)
	if err != nil {
		return core.ArtifactRef{}, err
	}
	repoRef.Branch = strings.TrimSpace(branch)
	return repoRef, nil
}

// artifactBranchKey builds a stable map key for artifact+branch rows.
func artifactBranchKey(artifactRef string, branch string) string {
	return strings.TrimSpace(artifactRef) + "\x00" + strings.TrimSpace(branch)
}

// parseOptionalRepoRef parses artifact_ref when provided.
func parseOptionalRepoRef(value string) (core.ArtifactRef, error) {
	value = strings.TrimSpace(value)
	if value == "" {
		return core.ArtifactRef{}, nil
	}
	return parseArtifactRef(value)
}

// containsString reports whether a value exists in a slice.
func containsString(values []string, target string) bool {
	for _, value := range values {
		if value == target {
			return true
		}
	}
	return false
}

// toolResult returns a JSON-encoded MCP tool response.
func toolResult(payload any) (*mcp.CallToolResult, error) {
	raw, err := json.MarshalIndent(payload, "", "  ")
	if err != nil {
		return toolError(fmt.Errorf("marshal response: %w", err))
	}
	return mcp.NewToolResultText(string(raw)), nil
}

// toolError wraps an error in an MCP error response.
func toolError(err error) (*mcp.CallToolResult, error) {
	if err == nil {
		err = fmt.Errorf("unknown error")
	}
	return mcp.NewToolResultError(err.Error()), nil
}
