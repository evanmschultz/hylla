// Package cli provides tests for MCP tool handlers.
package cli

import (
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/mark3labs/mcp-go/mcp"
	mcpserver "github.com/mark3labs/mcp-go/server"
)

// newTestMCPServer builds a minimal MCP server with a stub graph registry.
func newTestMCPServer(storage *stubStorage) *mcpServer {
	config := defaultTestConfig()
	registry := &graphRegistry{
		logger:       &stubLogger{},
		schema:       "schema",
		defaultGraph: "local",
		strict:       false,
		graphs: map[string]*graphTarget{
			"local": {
				name:          "local",
				backend:       "dgraph",
				addr:          config.Dgraph.Addr,
				storage:       storage,
				origin:        graphOriginConfig,
				metadataCache: newRepoMetadataCache(1 * time.Minute),
			},
		},
	}
	return &mcpServer{
		logger:   &stubLogger{},
		storage:  storage,
		config:   config,
		schema:   "schema",
		registry: registry,
		tasks:    newTaskManager(&stubLogger{}),
		guard:    newGuardrails(),
		options:  GlobalOptions{},
	}
}

// decodeToolJSON unmarshals a tool response JSON payload into the target.
func decodeToolJSON(t *testing.T, result *mcp.CallToolResult, target any) {
	t.Helper()
	if result == nil || len(result.Content) == 0 {
		t.Fatalf("expected tool content")
	}
	var raw string
	switch content := result.Content[0].(type) {
	case mcp.TextContent:
		raw = content.Text
	case *mcp.TextContent:
		raw = content.Text
	default:
		t.Fatalf("unexpected content type %T", result.Content[0])
	}
	if err := json.Unmarshal([]byte(raw), target); err != nil {
		t.Fatalf("unmarshal tool result: %v", err)
	}
}

// TestHandleGraphList verifies graph list handler responses.
func TestHandleGraphList(t *testing.T) {
	t.Parallel()
	server := newTestMCPServer(&stubStorage{})
	result, err := server.handleGraphList(context.Background(), mcp.CallToolRequest{})
	if err != nil {
		t.Fatalf("handleGraphList: %v", err)
	}
	var response graphListResponse
	decodeToolJSON(t, result, &response)
	if len(response.Graphs) != 1 || response.Graphs[0].Name != "local" {
		t.Fatalf("expected local graph in response")
	}
}

// TestHandleConfigRefresh verifies config refresh reloads graph registry data.
func TestHandleConfigRefresh(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	configDir := filepath.Join(dir, ".hylla")
	if err := os.MkdirAll(configDir, 0o700); err != nil {
		t.Fatalf("mkdir config dir: %v", err)
	}
	configPath := filepath.Join(configDir, "config.toml")
	configBody := `
[mcp]
default_graph = "remote"
strict_graph_ref = false
discover_repo_graph = false
discover_local_graphs = false

[graphs.remote]
backend = "dgraph"
addr = "localhost:9080"
`
	if err := os.WriteFile(configPath, []byte(configBody), 0o600); err != nil {
		t.Fatalf("write config: %v", err)
	}
	server, err := newMCPServer(&stubLogger{}, &stubStorage{}, defaultTestConfig(), "schema", GlobalOptions{})
	if err != nil {
		t.Fatalf("newMCPServer: %v", err)
	}
	req := mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Arguments: map[string]any{
				"config_path": configPath,
			},
		},
	}
	result, err := server.handleConfigRefresh(context.Background(), req)
	if err != nil {
		t.Fatalf("handleConfigRefresh: %v", err)
	}
	var response configRefreshResponse
	decodeToolJSON(t, result, &response)
	if response.ConfigPath != configPath {
		t.Fatalf("expected config_path %q, got %q", configPath, response.ConfigPath)
	}
	if response.DefaultGraph != "remote" {
		t.Fatalf("expected default_graph remote, got %q", response.DefaultGraph)
	}
	if len(response.Graphs) != 1 || response.Graphs[0].Name != "remote" {
		t.Fatalf("expected remote graph in response")
	}
}

// TestHandleDQLQuery verifies ad-hoc DQL queries are executed.
func TestHandleDQLQuery(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{queryResponse: []byte(`{"data":{"q":[]}}`)}
	server := newTestMCPServer(storage)
	req := mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Arguments: map[string]any{
				"query": "{ q(func: has(id), first: 1) { id } }",
			},
		},
	}
	result, err := server.handleDQLQuery(context.Background(), req)
	if err != nil {
		t.Fatalf("handleDQLQuery: %v", err)
	}
	if storage.lastQuery == "" {
		t.Fatalf("expected query to be executed")
	}
	var response map[string]any
	decodeToolJSON(t, result, &response)
	if response["graph_ref"] != "local" {
		t.Fatalf("expected graph_ref to be local")
	}
}

// TestHandleRepoOverview verifies artifact overview queries run.
func TestHandleRepoOverview(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{queryResponse: []byte(`{"data":{"projects":[]}}`)}
	server := newTestMCPServer(storage)
	req := mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Arguments: map[string]any{
				"artifact_ref":    "repo@main",
				"include_summary": false,
			},
		},
	}
	result, err := server.handleRepoOverview(context.Background(), req)
	if err != nil {
		t.Fatalf("handleRepoOverview: %v", err)
	}
	if storage.lastQuery == "" {
		t.Fatalf("expected overview query to run")
	}
	var response map[string]any
	decodeToolJSON(t, result, &response)
	if response["graph_ref"] != "local" {
		t.Fatalf("expected graph_ref to be local")
	}
}

// TestHandleRepoList_Metadata verifies artifact list resolves from artifact metadata.
func TestHandleRepoList_Metadata(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{queryResponse: []byte(`{"repos":[{"artifact_ref":"github.com/charmbracelet/fang@main","current_snapshot":7}]}`)}
	server := newTestMCPServer(storage)
	req := mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Arguments: map[string]any{
				"limit": 20,
			},
		},
	}
	result, err := server.handleRepoList(context.Background(), req)
	if err != nil {
		t.Fatalf("handleRepoList: %v", err)
	}
	if !strings.Contains(storage.lastQuery, "type(artifact.Metadata)") {
		t.Fatalf("expected artifact.Metadata query, got %q", storage.lastQuery)
	}
	var response map[string]any
	decodeToolJSON(t, result, &response)
	if response["graph_ref"] != "local" {
		t.Fatalf("expected graph_ref local, got %v", response["graph_ref"])
	}
	if response["source"] != "artifact.Metadata" {
		t.Fatalf("expected source artifact.Metadata, got %v", response["source"])
	}
	if int(response["count"].(float64)) != 1 {
		t.Fatalf("expected count 1, got %v", response["count"])
	}
	artifacts, ok := response["artifacts"].([]any)
	if !ok || len(artifacts) != 1 {
		t.Fatalf("expected one artifact row, got %#v", response["artifacts"])
	}
	row, ok := artifacts[0].(map[string]any)
	if !ok {
		t.Fatalf("expected artifact row object, got %#v", artifacts[0])
	}
	if row["artifact_ref"] != "github.com/charmbracelet/fang@main" {
		t.Fatalf("expected fang artifact_ref, got %v", row["artifact_ref"])
	}
}

// TestHandleRepoList_ProjectFallback verifies code.Project fallback when artifact metadata is empty.
func TestHandleRepoList_ProjectFallback(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{
		queryResponses: [][]byte{
			[]byte(`{"repos":[]}`),
			[]byte(`{"projects":[{"artifact_ref":"github.com/charmbracelet/fang@main"},{"artifact_ref":"github.com/charmbracelet/fang@main"},{"artifact_ref":"example.com/other@main"}]}`),
		},
	}
	server := newTestMCPServer(storage)
	result, err := server.handleRepoList(context.Background(), mcp.CallToolRequest{})
	if err != nil {
		t.Fatalf("handleRepoList: %v", err)
	}
	if storage.queryResponseIndex != 2 {
		t.Fatalf("expected two queries (metadata + project fallback), got %d", storage.queryResponseIndex)
	}
	var response map[string]any
	decodeToolJSON(t, result, &response)
	if response["source"] != "code.Project" {
		t.Fatalf("expected source code.Project, got %v", response["source"])
	}
	if int(response["count"].(float64)) != 2 {
		t.Fatalf("expected deduped count 2, got %v", response["count"])
	}
}

// TestHandleKeywordSearch verifies keyword search queries run.
func TestHandleKeywordSearch(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{queryResponse: []byte(`{"data":{"results":[]}}`)}
	server := newTestMCPServer(storage)
	req := mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Arguments: map[string]any{
				"query":     "logger",
				"fields":    []string{"content"},
				"node_type": "block",
			},
		},
	}
	result, err := server.handleKeywordSearch(context.Background(), req)
	if err != nil {
		t.Fatalf("handleKeywordSearch: %v", err)
	}
	if storage.lastQuery == "" {
		t.Fatalf("expected keyword query to run")
	}
	var response map[string]any
	decodeToolJSON(t, result, &response)
	if response["graph_ref"] != "local" {
		t.Fatalf("expected graph_ref to be local")
	}
}

// TestHandleVectorSearch verifies vector search queries run.
func TestHandleVectorSearch(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{
		queryResponse:      []byte(`{"data":{"results":[]}}`),
		loadRepoMetadata:   core.ArtifactMetadata{ArtifactRef: core.ArtifactRef{ArtifactID: "repo", Branch: "main"}, EmbeddingMode: core.EmbeddingModeContentDocstring},
		loadRepoMetadataOK: true,
	}
	server := newTestMCPServer(storage)
	req := mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Arguments: map[string]any{
				"artifact_ref": "repo@main",
				"field":        "content",
				"vector":       []float32{0.1, 0.2},
				"limit":        1,
			},
		},
	}
	result, err := server.handleVectorSearch(context.Background(), req)
	if err != nil {
		t.Fatalf("handleVectorSearch: %v", err)
	}
	if storage.lastQuery == "" {
		t.Fatalf("expected vector query to run")
	}
	var response map[string]any
	decodeToolJSON(t, result, &response)
	if response["graph_ref"] != "local" {
		t.Fatalf("expected graph_ref to be local")
	}
}

// TestHandleFindReferences verifies reference queries run.
func TestHandleFindReferences(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{queryResponse: []byte(`{"data":{"root":[]}}`)}
	server := newTestMCPServer(storage)
	req := mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Arguments: map[string]any{
				"artifact_ref": "repo@main",
				"node_id":      "id",
				"node_type":    "block",
				"direction":    "inbound",
				"limit":        1,
			},
		},
	}
	result, err := server.handleFindReferences(context.Background(), req)
	if err != nil {
		t.Fatalf("handleFindReferences: %v", err)
	}
	if storage.lastQuery == "" {
		t.Fatalf("expected references query to run")
	}
	var response map[string]any
	decodeToolJSON(t, result, &response)
	if response["graph_ref"] != "local" {
		t.Fatalf("expected graph_ref to be local")
	}
}

// TestHandleGraphNav verifies graph navigation queries run.
func TestHandleGraphNav(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{queryResponse: []byte(`{"data":{"nav":[]}}`)}
	server := newTestMCPServer(storage)
	req := mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Arguments: map[string]any{
				"artifact_ref": "repo@main",
				"node_id":      "id",
				"edge":         "contains",
				"direction":    "outbound",
				"depth":        2,
				"limit":        1,
			},
		},
	}
	result, err := server.handleGraphNav(context.Background(), req)
	if err != nil {
		t.Fatalf("handleGraphNav: %v", err)
	}
	if storage.lastQuery == "" {
		t.Fatalf("expected nav query to run")
	}
	if !strings.Contains(storage.lastQuery, "depth: 3") {
		t.Fatalf("expected graph nav to include root and two hops")
	}
	var response map[string]any
	decodeToolJSON(t, result, &response)
	if response["graph_ref"] != "local" {
		t.Fatalf("expected graph_ref to be local")
	}
}

// TestHandleNodeFull verifies node expansion queries run.
func TestHandleNodeFull(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{
		queryResponse:      []byte(`{"data":{"node":[]}}`),
		loadRepoMetadata:   core.ArtifactMetadata{ArtifactRef: core.ArtifactRef{ArtifactID: "repo", Branch: "main"}},
		loadRepoMetadataOK: true,
	}
	server := newTestMCPServer(storage)
	req := mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Arguments: map[string]any{
				"artifact_ref": "repo@main",
				"node_id":      "id",
				"limit":        1,
			},
		},
	}
	result, err := server.handleNodeFull(context.Background(), req)
	if err != nil {
		t.Fatalf("handleNodeFull: %v", err)
	}
	if storage.lastQuery == "" {
		t.Fatalf("expected node query to run")
	}
	var response map[string]any
	decodeToolJSON(t, result, &response)
	if response["graph_ref"] != "local" {
		t.Fatalf("expected graph_ref to be local")
	}
}

// TestHandleTaskGet verifies task lookup responses.
func TestHandleTaskGet(t *testing.T) {
	t.Parallel()
	server := newTestMCPServer(&stubStorage{})
	task, err := server.tasks.Start(context.Background(), "noop", nil, func(context.Context, *taskState) error {
		return nil
	})
	if err != nil {
		t.Fatalf("start task: %v", err)
	}
	req := mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Arguments: map[string]any{
				"task_id": task.ID,
			},
		},
	}
	result, err := server.handleTaskGet(context.Background(), req)
	if err != nil {
		t.Fatalf("handleTaskGet: %v", err)
	}
	var response map[string]any
	decodeToolJSON(t, result, &response)
	if response["id"] != task.ID {
		t.Fatalf("expected task id %q, got %v", task.ID, response["id"])
	}
}

// TestRegisterTools verifies tool registration does not panic.
func TestRegisterTools(t *testing.T) {
	t.Parallel()
	server := newTestMCPServer(&stubStorage{})
	registry := mcpserver.NewMCPServer("test", "dev")
	server.registerTools(registry)
	tools := registry.ListTools()
	if len(tools) == 0 {
		t.Fatalf("expected tools to be registered")
	}
}

// TestToolError_Nil verifies toolError handles nil errors.
func TestToolError_Nil(t *testing.T) {
	t.Parallel()
	result, err := toolError(nil)
	if err != nil {
		t.Fatalf("toolError: %v", err)
	}
	if result == nil || !result.IsError {
		t.Fatalf("expected error result")
	}
}

// TestToolResult_MarshalError verifies toolResult reports marshal failures.
func TestToolResult_MarshalError(t *testing.T) {
	t.Parallel()
	ch := make(chan int)
	result, err := toolResult(ch)
	if err != nil {
		t.Fatalf("toolResult: %v", err)
	}
	if result == nil || !result.IsError {
		t.Fatalf("expected error result")
	}
}

// TestToolHelpers verifies helper mappings for predicates and edges.
func TestToolHelpers(t *testing.T) {
	t.Parallel()
	if embeddingPredicate("summary") != "summary_embedding" {
		t.Fatalf("expected summary embedding predicate")
	}
	if embeddingPredicate("content") != "content_embedding" {
		t.Fatalf("expected content embedding predicate")
	}
	if dgraphTypeForSearch("package") != "code.Package" {
		t.Fatalf("expected package Dgraph type")
	}
	if dgraphTypeForSearch("project") != "code.Project" {
		t.Fatalf("expected project Dgraph type")
	}
	if navEdge("contains") != "code.contains" {
		t.Fatalf("expected contains edge")
	}
	if navEdge("depends_on_package") != "code.depends_on_package" {
		t.Fatalf("expected depends_on_package edge")
	}
	if navEdge("unknown") != "code.depends_on" {
		t.Fatalf("expected default depends_on edge")
	}
}

// TestReferenceEdge verifies reference edge selection for node types.
func TestReferenceEdge(t *testing.T) {
	t.Parallel()
	if referenceEdge("package") != "code.depends_on_package" {
		t.Fatalf("expected package reference edge")
	}
	if referenceEdge("block") != "code.depends_on" {
		t.Fatalf("expected default reference edge")
	}
}

// TestNormalizeKeywordFields_Invalid verifies invalid field errors.
func TestNormalizeKeywordFields_Invalid(t *testing.T) {
	t.Parallel()
	if _, err := normalizeKeywordFields([]string{"nope"}); err == nil {
		t.Fatalf("expected unknown field error")
	}
}
