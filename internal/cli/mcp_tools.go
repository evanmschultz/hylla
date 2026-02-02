// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"encoding/json"
	"fmt"
	"strings"

	"github.com/mark3labs/mcp-go/mcp"
	mcpserver "github.com/mark3labs/mcp-go/server"

	"github.com/evanmschultz/hylla/internal/core"
)

// registerTools wires MCP tools to their handlers.
func (s *mcpServer) registerTools(server *mcpserver.MCPServer) {
	if s == nil || server == nil {
		return
	}
	server.AddTool(mcp.NewTool("hylla.graph.list",
		mcp.WithDescription("List configured graphs and defaults."),
	), s.handleGraphList)

	server.AddTool(mcp.NewTool("hylla.config.refresh",
		mcp.WithDescription("Reload config and refresh graph registry."),
		mcp.WithString("config_path", mcp.Description("Optional config path override")),
	), s.handleConfigRefresh)

	server.AddTool(mcp.NewTool("hylla.dql.query",
		mcp.WithDescription("Run ad-hoc DQL queries (guardrailed; no mutations)."),
		mcp.WithString("query", mcp.Required(), mcp.Description("DQL query")),
		mcp.WithString("repo_ref", mcp.Description("Repo ref for enrichment checks (repo@branch)")),
		mcp.WithString("graph_ref", mcp.Description("Graph registry key")),
		mcp.WithObject("vars",
			mcp.Description("DQL variables map"),
			mcp.AdditionalProperties(map[string]any{"type": "string"}),
		),
	), s.handleDQLQuery)

	server.AddTool(mcp.NewTool("hylla.repo.overview",
		mcp.WithDescription("Summarize repo metadata with example nodes."),
		mcp.WithString("repo_ref", mcp.Required(), mcp.Description("Repo ref (repo@branch)")),
		mcp.WithString("graph_ref", mcp.Description("Graph registry key")),
		mcp.WithNumber("limit", mcp.Description("Max items per section")),
		mcp.WithBoolean("include_summary", mcp.Description("Include summaries in results")),
	), s.handleRepoOverview)

	server.AddTool(mcp.NewTool("hylla.search.keyword",
		mcp.WithDescription("Keyword search across summaries/docstrings/content."),
		mcp.WithString("query", mcp.Required(), mcp.Description("Search terms")),
		mcp.WithArray("fields",
			mcp.Description("Fields to search"),
			mcp.WithStringEnumItems([]string{"summary", "docstring", "content"}),
		),
		mcp.WithString("node_type", mcp.Description("block|package|project|any"), mcp.Enum("block", "package", "project", "any")),
		mcp.WithNumber("limit", mcp.Description("Max results per type")),
		mcp.WithString("repo_ref", mcp.Description("Repo ref (repo@branch)")),
		mcp.WithString("graph_ref", mcp.Description("Graph registry key")),
	), s.handleKeywordSearch)

	server.AddTool(mcp.NewTool("hylla.search.vector",
		mcp.WithDescription("Vector similarity search over embeddings."),
		mcp.WithString("field", mcp.Required(), mcp.Description("Embedding field"), mcp.Enum("summary", "content", "docstring")),
		mcp.WithArray("vector", mcp.Description("Embedding vector"), mcp.WithNumberItems()),
		mcp.WithString("query_text", mcp.Description("Optional text to embed for the query")),
		mcp.WithString("embedding_model", mcp.Description("Optional embedding model override")),
		mcp.WithString("node_type", mcp.Description("block|package|project|any"), mcp.Enum("block", "package", "project", "any")),
		mcp.WithNumber("limit", mcp.Description("Max results per type")),
		mcp.WithString("repo_ref", mcp.Description("Repo ref (repo@branch)")),
		mcp.WithString("graph_ref", mcp.Description("Graph registry key")),
	), s.handleVectorSearch)

	server.AddTool(mcp.NewTool("hylla.refs.find",
		mcp.WithDescription("Find inbound/outbound references for a node."),
		mcp.WithString("repo_ref", mcp.Required(), mcp.Description("Repo ref (repo@branch)")),
		mcp.WithString("node_id", mcp.Required(), mcp.Description("Stable node ID")),
		mcp.WithString("node_type", mcp.Description("block|package"), mcp.Enum("block", "package")),
		mcp.WithString("direction", mcp.Description("inbound|outbound"), mcp.Enum("inbound", "outbound")),
		mcp.WithNumber("limit", mcp.Description("Max references")),
		mcp.WithString("graph_ref", mcp.Description("Graph registry key")),
	), s.handleFindReferences)

	server.AddTool(mcp.NewTool("hylla.graph.nav",
		mcp.WithDescription("Traverse graph edges with recursion."),
		mcp.WithString("repo_ref", mcp.Required(), mcp.Description("Repo ref (repo@branch)")),
		mcp.WithString("node_id", mcp.Required(), mcp.Description("Stable node ID")),
		mcp.WithString("edge", mcp.Required(), mcp.Description("Edge to traverse"), mcp.Enum("contains", "depends_on", "depends_on_package", "defines_value_of")),
		mcp.WithString("direction", mcp.Description("inbound|outbound"), mcp.Enum("inbound", "outbound")),
		mcp.WithNumber("depth", mcp.Description("Recurse depth (max guardrail)")),
		mcp.WithNumber("limit", mcp.Description("Max roots")),
		mcp.WithString("graph_ref", mcp.Description("Graph registry key")),
	), s.handleGraphNav)

	server.AddTool(mcp.NewTool("hylla.node.full",
		mcp.WithDescription("Expand a node with all predicates and reverse edges."),
		mcp.WithString("repo_ref", mcp.Required(), mcp.Description("Repo ref (repo@branch)")),
		mcp.WithString("node_id", mcp.Required(), mcp.Description("Stable node ID")),
		mcp.WithString("graph_ref", mcp.Description("Graph registry key")),
		mcp.WithNumber("limit", mcp.Description("Max reverse edges")),
	), s.handleNodeFull)

	server.AddTool(mcp.NewTool("hylla.ingest",
		mcp.WithDescription("Ingest a repo snapshot (structural or enrichment modes)."),
		mcp.WithString("repo_dir", mcp.Required(), mcp.Description("Repo path to ingest")),
		mcp.WithString("repo_id", mcp.Description("Override repo_id (default: module path)")),
		mcp.WithString("branch", mcp.Description("Override git branch")),
		mcp.WithString("commit", mcp.Description("Override git commit hash")),
		mcp.WithString("run_id", mcp.Description("Override ingest run ID")),
		mcp.WithString("enrichment_mode", mcp.Description("structural_only|embeddings_only|full_enrichment"),
			mcp.Enum(core.EnrichmentModeStructuralOnly, core.EnrichmentModeEmbeddingsOnly, core.EnrichmentModeFull),
		),
		mcp.WithString("graph_ref", mcp.Description("Graph registry key")),
	), s.handleIngest)

	server.AddTool(mcp.NewTool("hylla.task.get",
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
		if strings.TrimSpace(args.RepoRef) == "" {
			return toolError(fmt.Errorf("repo_ref is required for summary/embedding queries"))
		}
		repoRef, err := parseRepoRef(args.RepoRef)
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

// handleRepoOverview returns a high-level repo summary.
func (s *mcpServer) handleRepoOverview(ctx context.Context, req mcp.CallToolRequest) (*mcp.CallToolResult, error) {
	if s == nil {
		return toolError(fmt.Errorf("mcp server is nil"))
	}
	var args repoOverviewArgs
	if err := req.BindArguments(&args); err != nil {
		return toolError(fmt.Errorf("parse arguments: %w", err))
	}
	repoRef, err := parseRepoRef(args.RepoRef)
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
	storage, err := graph.requireDgraphStorage()
	if err != nil {
		return toolError(err)
	}
	if args.IncludeSummary {
		if err := s.ensureQueryMetadata(ctx, graph, repoRef, queryNeeds{Summary: true}); err != nil {
			return toolError(err)
		}
	}
	query := buildRepoOverviewQuery(repoRef, limit, args.IncludeSummary)
	raw, err := storage.Query(ctx, query, nil)
	if err != nil {
		return toolError(err)
	}
	return toolResult(map[string]any{
		"graph_ref": graph.name,
		"response":  json.RawMessage(raw),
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
	fields, err := normalizeKeywordFields(args.Fields)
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
	repoRef, err := parseOptionalRepoRef(args.RepoRef)
	if err != nil {
		return toolError(err)
	}
	if containsString(fields, "summary") {
		if repoRef.RepoID == "" {
			return toolError(fmt.Errorf("repo_ref is required when searching summaries"))
		}
		if err := s.ensureQueryMetadata(ctx, graph, repoRef, queryNeeds{Summary: true}); err != nil {
			return toolError(err)
		}
	}
	filter, err := buildKeywordFilter(fields, args.Query)
	if err != nil {
		return toolError(err)
	}
	nodeType := normalizeNodeType(args.NodeType, "block")
	switch nodeType {
	case "block", "package", "project", "any":
	default:
		return toolError(fmt.Errorf("unknown node_type %q", nodeType))
	}
	switch nodeType {
	case "block", "package", "project", "any":
	default:
		return toolError(fmt.Errorf("unknown node_type %q", nodeType))
	}
	response := map[string]any{
		"graph_ref": graph.name,
	}
	if nodeType == "any" {
		filterClause := filter
		if repoRef.RepoID != "" {
			filterClause = fmt.Sprintf("eq(repo_ref, %q) AND (%s)", repoRef.String(), filter)
		}
		query := fmt.Sprintf(`{
  blocks(func: type(code.Block), first: %d) @filter(%s) {
    id repo_ref parent_id file_path block_kind docstring summary
  }
  packages(func: type(code.Package), first: %d) @filter(%s) {
    id repo_ref parent_id docstring summary
  }
  projects(func: type(code.Project), first: %d) @filter(%s) {
    id repo_ref docstring summary
  }
}`, limit, filterClause, limit, filterClause, limit, filterClause)
		raw, err := storage.Query(ctx, query, nil)
		if err != nil {
			return toolError(err)
		}
		response["response"] = json.RawMessage(raw)
		return toolResult(response)
	}
	query := keywordSearchQuery(dgraphTypeForSearch(nodeType), filter, repoRef, limit)
	raw, err := storage.Query(ctx, query, nil)
	if err != nil {
		return toolError(err)
	}
	response["response"] = json.RawMessage(raw)
	return toolResult(response)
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
	field := normalizeEmbeddingField(args.Field)
	if field == "" {
		return toolError(fmt.Errorf("field must be summary, content, or docstring"))
	}
	graph, err := s.registry.selectGraph(args.GraphRef)
	if err != nil {
		return toolError(err)
	}
	storage, err := graph.requireDgraphStorage()
	if err != nil {
		return toolError(err)
	}
	repoRef, err := parseOptionalRepoRef(args.RepoRef)
	if err != nil {
		return toolError(err)
	}
	if repoRef.RepoID == "" {
		return toolError(fmt.Errorf("repo_ref is required for vector search"))
	}
	if err := s.ensureVectorMetadata(ctx, graph, repoRef, field); err != nil {
		return toolError(err)
	}
	vector := args.Vector
	if len(vector) == 0 && strings.TrimSpace(args.QueryText) == "" {
		return toolError(fmt.Errorf("vector or query_text is required"))
	}
	if len(vector) == 0 {
		embedded, err := s.embedQueryText(ctx, strings.TrimSpace(args.QueryText), args.EmbeddingModel)
		if err != nil {
			return toolError(err)
		}
		vector = embedded
	}
	predicate := embeddingPredicate(field)
	nodeType := normalizeNodeType(args.NodeType, "block")
	response := map[string]any{
		"graph_ref": graph.name,
	}
	if nodeType == "any" {
		blockRoot, err := buildVectorSearchRoot("blocks", "code.Block", predicate, repoRef, limit, vector)
		if err != nil {
			return toolError(err)
		}
		packageRoot, err := buildVectorSearchRoot("packages", "code.Package", predicate, repoRef, limit, vector)
		if err != nil {
			return toolError(err)
		}
		projectRoot, err := buildVectorSearchRoot("projects", "code.Project", predicate, repoRef, limit, vector)
		if err != nil {
			return toolError(err)
		}
		query := fmt.Sprintf("{\n  %s\n  %s\n  %s\n}", blockRoot, packageRoot, projectRoot)
		raw, err := storage.Query(ctx, query, nil)
		if err != nil {
			return toolError(err)
		}
		response["response"] = json.RawMessage(raw)
		return toolResult(response)
	}
	dgraphType := dgraphTypeForSearch(nodeType)
	query, err := buildVectorSearchQuery(dgraphType, predicate, repoRef, limit, vector)
	if err != nil {
		return toolError(err)
	}
	raw, err := storage.Query(ctx, query, nil)
	if err != nil {
		return toolError(err)
	}
	response["response"] = json.RawMessage(raw)
	return toolResult(response)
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
	repoRef, err := parseRepoRef(args.RepoRef)
	if err != nil {
		return toolError(err)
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
	storage, err := graph.requireDgraphStorage()
	if err != nil {
		return toolError(err)
	}
	edge := referenceEdge(nodeType)
	inbound := direction == "inbound"
	query := buildFindReferencesQuery(edge, inbound, repoRef, nodeID, limit)
	raw, err := storage.Query(ctx, query, nil)
	if err != nil {
		return toolError(err)
	}
	return toolResult(map[string]any{
		"graph_ref": graph.name,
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
	repoRef, err := parseRepoRef(args.RepoRef)
	if err != nil {
		return toolError(err)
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
	storage, err := graph.requireDgraphStorage()
	if err != nil {
		return toolError(err)
	}
	edgeValue := strings.ToLower(strings.TrimSpace(args.Edge))
	switch edgeValue {
	case "contains", "depends_on", "depends_on_package", "defines_value_of":
	default:
		return toolError(fmt.Errorf("unknown edge %q", edgeValue))
	}
	direction := normalizeDirection(args.Direction, "outbound")
	switch direction {
	case "inbound", "outbound":
	default:
		return toolError(fmt.Errorf("unknown direction %q", direction))
	}
	edge := navEdge(edgeValue)
	inbound := direction == "inbound"
	query := buildGraphNavQuery(edge, inbound, repoRef, nodeID, limit, depth)
	raw, err := storage.Query(ctx, query, nil)
	if err != nil {
		return toolError(err)
	}
	return toolResult(map[string]any{
		"graph_ref": graph.name,
		"response":  json.RawMessage(raw),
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
	repoRef, err := parseRepoRef(args.RepoRef)
	if err != nil {
		return toolError(err)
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
	storage, err := graph.requireDgraphStorage()
	if err != nil {
		return toolError(err)
	}
	query := buildNodeFullQuery(repoRef, nodeID, limit)
	raw, err := storage.Query(ctx, query, nil)
	if err != nil {
		return toolError(err)
	}
	return toolResult(map[string]any{
		"graph_ref": graph.name,
		"response":  json.RawMessage(raw),
	})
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
func (s *mcpServer) ensureQueryMetadata(ctx context.Context, graph *graphTarget, repoRef core.RepoRef, needs queryNeeds) error {
	if graph == nil {
		return fmt.Errorf("graph target is nil")
	}
	metadata, exists, err := graph.loadRepoMetadata(ctx, repoRef)
	if err != nil {
		return err
	}
	if !exists {
		return fmt.Errorf("repo metadata not found for %s", repoRef.String())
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
func (s *mcpServer) ensureVectorMetadata(ctx context.Context, graph *graphTarget, repoRef core.RepoRef, field string) error {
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

// navEdge maps edge names to predicate names.
func navEdge(edge string) string {
	switch strings.ToLower(strings.TrimSpace(edge)) {
	case "contains":
		return "code.contains"
	case "depends_on_package":
		return "code.depends_on_package"
	case "defines_value_of":
		return "code.defines_value_of"
	default:
		return "code.depends_on"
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

// normalizeKeywordFields validates keyword search field selections.
func normalizeKeywordFields(fields []string) ([]string, error) {
	if len(fields) == 0 {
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

// parseOptionalRepoRef parses repo_ref when provided.
func parseOptionalRepoRef(value string) (core.RepoRef, error) {
	value = strings.TrimSpace(value)
	if value == "" {
		return core.RepoRef{}, nil
	}
	return parseRepoRef(value)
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
