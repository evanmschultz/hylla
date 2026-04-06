// Package cli provides tests for MCP tool handlers.
package cli

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/resources/llm"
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

// TestHandleConfigRefresh_ReconfiguresLLMMetadataStore verifies config refresh reapplies metadata refresh settings to the shared store.
func TestHandleConfigRefresh_ReconfiguresLLMMetadataStore(t *testing.T) {
	metadataServer := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch r.URL.Path {
		case "/structured_models.json":
			_, _ = w.Write([]byte(`{"models":[{"provider_type":"openai","model_id":"gpt-qa-runtime","mode":"json_schema","context_window":64000},{"provider_type":"openai","model_id":"gpt-4o-mini-2024-07-18","mode":"json_schema","context_window":128000}]}`))
		case "/model_pricing.json":
			_, _ = w.Write([]byte(`{"schema_version":1,"currency":"USD","entries":[{"provider_type":"openai","operation":"completion","model_id":"gpt-qa-runtime","pricing_mode":"static","rates_per_million":{"input":1,"output":2},"source_keys":["qa"]}]}`))
		default:
			http.NotFound(w, r)
		}
	}))
	defer metadataServer.Close()

	dir := t.TempDir()
	configDir := filepath.Join(dir, ".hylla")
	if err := os.MkdirAll(configDir, 0o700); err != nil {
		t.Fatalf("mkdir config dir: %v", err)
	}
	metadataCacheDir := filepath.Join(dir, "metadata-cache")
	if err := os.MkdirAll(metadataCacheDir, 0o700); err != nil {
		t.Fatalf("mkdir metadata cache dir: %v", err)
	}
	configPath := filepath.Join(configDir, "config.toml")
	configBody := `
[metadata]
enabled = true
source_base_url = "` + metadataServer.URL + `"
cache_dir = "` + metadataCacheDir + `"
refresh_ttl = "12h"
fetch_timeout = "45s"
background_refresh = false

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

	originalStore := llm.DefaultMetadataStore()
	testStore := llm.NewMetadataStore(llm.MetadataStoreOptions{})
	llm.SetDefaultMetadataStore(testStore)
	t.Cleanup(func() {
		testStore.Close()
		llm.SetDefaultMetadataStore(originalStore)
	})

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
	if _, err := server.handleConfigRefresh(context.Background(), req); err != nil {
		t.Fatalf("handleConfigRefresh: %v", err)
	}

	snapshot := testStore.Snapshot()
	if snapshot.SourceKind != "remote" {
		t.Fatalf("expected metadata store snapshot source_kind remote, got %q", snapshot.SourceKind)
	}
	if _, ok := llm.MatchStructuredModel("openai", "gpt-qa-runtime", snapshot.Structured); !ok {
		t.Fatalf("expected refreshed structured metadata to include gpt-qa-runtime")
	}
	entry, ok := llm.MatchModelPricing("openai", string(llm.PricingOperationCompletion), "gpt-qa-runtime", snapshot.Pricing)
	if !ok {
		t.Fatalf("expected refreshed pricing metadata to include gpt-qa-runtime")
	}
	if entry.RatesPerMillion == nil || entry.RatesPerMillion.Input != 1 {
		t.Fatalf("expected refreshed pricing metadata to preserve input rate, got %+v", entry.RatesPerMillion)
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
	storage := &stubStorage{
		queryResponse: []byte(`{"data":{"metadata":[{"llm_cost_summary":"{\"latest_run\":{\"run_id\":\"inspect-01\",\"embedding_calls\":2,\"costs\":{\"estimated_usd\":0.0123},\"updated_at\":\"2026-03-31T20:00:00Z\"},\"lineage\":{\"embedding_calls\":4,\"costs\":{\"estimated_usd\":0.0345},\"updated_at\":\"2026-03-31T20:00:00Z\"}}"}],"projects":[]}}`),
		loadRepoMetadata: core.ArtifactMetadata{
			ArtifactRef:      core.ArtifactRef{ArtifactID: "repo", Branch: "main"},
			CurrentSnapshot:  1,
			IngestSnapshot:   1,
			EnrichmentMode:   core.EnrichmentModeFull,
			SummaryAvailable: true,
			EnrichmentStatus: core.EnrichmentStatusComplete,
		},
		loadRepoMetadataOK: true,
	}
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
	rawResponse, ok := response["response"].(map[string]any)
	if !ok {
		t.Fatalf("expected response payload object, got %#v", response["response"])
	}
	data, ok := rawResponse["data"].(map[string]any)
	if !ok {
		t.Fatalf("expected nested data payload, got %#v", rawResponse)
	}
	metadata, ok := data["metadata"].([]any)
	if !ok || len(metadata) != 1 {
		t.Fatalf("expected one metadata row, got %#v", data["metadata"])
	}
	row, ok := metadata[0].(map[string]any)
	if !ok {
		t.Fatalf("expected metadata row object, got %#v", metadata[0])
	}
	summary, ok := row["llm_cost_summary"].(map[string]any)
	if !ok {
		t.Fatalf("expected decoded llm_cost_summary object, got %#v", row["llm_cost_summary"])
	}
	if _, ok := summary["latest_run"].(map[string]any); !ok {
		t.Fatalf("expected latest_run section, got %#v", summary)
	}
}

// TestHandleRepoOverview_FallsBackWithoutSummary verifies artifact overview still returns metadata and structural rows when summaries are unavailable.
func TestHandleRepoOverview_FallsBackWithoutSummary(t *testing.T) {
	t.Parallel()

	storage := &stubStorage{
		queryResponse: []byte(`{"data":{"metadata":[{"enrichment_mode":"embeddings_only","summary_available":false}],"projects":[{"file_path":"cmd/hylla/main.go","block_kind":"project","summary":"CLI entrypoint"}],"packages":[],"blocks":[]}}`),
		loadRepoMetadata: core.ArtifactMetadata{
			ArtifactRef:      core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla-fixture-go", Branch: "main"},
			CurrentSnapshot:  1,
			IngestSnapshot:   1,
			EnrichmentMode:   core.EnrichmentModeEmbeddingsOnly,
			SummaryAvailable: false,
			EnrichmentStatus: core.EnrichmentStatusComplete,
			EmbeddingMode:    core.EmbeddingModeContentDocstring,
		},
		loadRepoMetadataOK: true,
	}
	server := newTestMCPServer(storage)
	req := mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Arguments: map[string]any{
				"artifact_ref":    "github.com/evanmschultz/hylla-fixture-go@main",
				"include_summary": true,
			},
		},
	}
	result, err := server.handleRepoOverview(context.Background(), req)
	if err != nil {
		t.Fatalf("handleRepoOverview: %v", err)
	}
	if !strings.Contains(storage.lastQuery, "file_path") {
		t.Fatalf("expected overview query to include structural rows, got %q", storage.lastQuery)
	}
	if strings.Contains(storage.lastQuery, "summary_context_ids") {
		t.Fatalf("expected overview query to omit summary fields when unavailable, got %q", storage.lastQuery)
	}
	var response map[string]any
	decodeToolJSON(t, result, &response)
	includeSummary, ok := response["include_summary"].(bool)
	if !ok {
		t.Fatalf("expected include_summary bool in response, got %#v", response["include_summary"])
	}
	if includeSummary {
		t.Fatalf("include_summary = true, want false when summaries are unavailable")
	}
	rawResponse, ok := response["response"].(map[string]any)
	if !ok {
		t.Fatalf("expected response payload object, got %#v", response["response"])
	}
	data, ok := rawResponse["data"].(map[string]any)
	if !ok {
		t.Fatalf("expected nested data payload, got %#v", rawResponse)
	}
	projects, ok := data["projects"].([]any)
	if !ok || len(projects) != 1 {
		t.Fatalf("expected one project row, got %#v", data["projects"])
	}
}

// TestHandleRepoMetadata verifies direct artifact metadata lookup returns decoded cost rollups.
func TestHandleRepoMetadata(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{
		loadRepoMetadata: core.ArtifactMetadata{
			ArtifactRef:          core.ArtifactRef{ArtifactID: "github.com/charmbracelet/fang", Branch: "main"},
			CurrentSnapshot:      7,
			IngestSnapshot:       9,
			SourceURL:            "https://github.com/charmbracelet/fang.git",
			ArtifactSubpath:      ".",
			LastStructuralCommit: "abc123",
			LastEmbeddingCommit:  "def456",
			EnrichmentMode:       core.EnrichmentModeEmbeddingsOnly,
			EmbeddingMode:        core.EmbeddingModeContentDocstring,
			EnrichmentStatus:     core.EnrichmentStatusComplete,
			ProcessedAt:          time.Date(2026, 3, 31, 20, 0, 0, 0, time.UTC),
			LLMCostSummary:       `{"latest_run":{"run_id":"inspect-01","embedding_calls":2,"costs":{"estimated_usd":0.0123}},"lineage":{"embedding_calls":4,"costs":{"estimated_usd":0.0345}}}`,
		},
		loadRepoMetadataOK: true,
	}
	server := newTestMCPServer(storage)
	req := mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Arguments: map[string]any{
				"artifact_ref": "github.com/charmbracelet/fang@main",
			},
		},
	}
	result, err := server.handleRepoMetadata(context.Background(), req)
	if err != nil {
		t.Fatalf("handleRepoMetadata: %v", err)
	}
	var response map[string]any
	decodeToolJSON(t, result, &response)
	if response["graph_ref"] != "local" {
		t.Fatalf("expected graph_ref local, got %v", response["graph_ref"])
	}
	if response["source"] != "artifact.Metadata" {
		t.Fatalf("expected source artifact.Metadata, got %v", response["source"])
	}
	metadata, ok := response["metadata"].(map[string]any)
	if !ok {
		t.Fatalf("expected metadata object, got %#v", response["metadata"])
	}
	if metadata["artifact_ref"] != "github.com/charmbracelet/fang@main" {
		t.Fatalf("expected artifact_ref fang@main, got %v", metadata["artifact_ref"])
	}
	summary, ok := metadata["llm_cost_summary"].(map[string]any)
	if !ok {
		t.Fatalf("expected decoded llm_cost_summary object, got %#v", metadata["llm_cost_summary"])
	}
	if _, ok := summary["latest_run"].(map[string]any); !ok {
		t.Fatalf("expected latest_run section, got %#v", summary)
	}
}

// TestHandleRepoList_Metadata verifies artifact list resolves from artifact metadata.
func TestHandleRepoList_Metadata(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{queryResponse: []byte(`{"repos":[{"artifact_ref":"github.com/charmbracelet/fang@main","current_snapshot":7,"llm_cost_summary":"{\"latest_run\":{\"run_id\":\"inspect-01\",\"embedding_calls\":2,\"costs\":{\"estimated_usd\":0.0123}},\"lineage\":{\"embedding_calls\":4,\"costs\":{\"estimated_usd\":0.0345}}}"}]}`)}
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
	summary, ok := row["llm_cost_summary"].(map[string]any)
	if !ok {
		t.Fatalf("expected decoded llm_cost_summary object, got %#v", row["llm_cost_summary"])
	}
	if _, ok := summary["lineage"].(map[string]any); !ok {
		t.Fatalf("expected lineage section, got %#v", summary)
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

// TestHandleRunList verifies historical run rows are returned from the durable ledger.
func TestHandleRunList(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{
		queryResponse: []byte(`{"calls":[
			{"artifact_ref":"github.com/charmbracelet/fang@main","run_id":"inspect-01","call_key":"summary-01","llm_operation":"summary","provider_type":"openai","provider_ref":"openai","model_reported":"gpt-4.1-mini","estimated_cost_usd":0.0012,"recorded_at":"2026-03-31T20:00:00Z"},
			{"artifact_ref":"github.com/charmbracelet/fang@main","run_id":"inspect-01","call_key":"embedding-01","llm_operation":"embedding","provider_type":"openai","provider_ref":"openai","model_reported":"text-embedding-3-small","estimated_cost_usd":0.0002,"recorded_at":"2026-03-31T20:00:01Z"}
		]}`),
		loadRepoMetadata:   core.ArtifactMetadata{ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/charmbracelet/fang", Branch: "main"}},
		loadRepoMetadataOK: true,
	}
	server := newTestMCPServer(storage)
	req := mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Arguments: map[string]any{
				"artifact_ref": "github.com/charmbracelet/fang@main",
			},
		},
	}
	result, err := server.handleRunList(context.Background(), req)
	if err != nil {
		t.Fatalf("handleRunList: %v", err)
	}
	var response map[string]any
	decodeToolJSON(t, result, &response)
	if int(response["count"].(float64)) != 1 {
		t.Fatalf("expected one run, got %v", response["count"])
	}
	runs, ok := response["runs"].([]any)
	if !ok || len(runs) != 1 {
		t.Fatalf("expected one run row, got %#v", response["runs"])
	}
	row, ok := runs[0].(map[string]any)
	if !ok {
		t.Fatalf("expected run row object, got %#v", runs[0])
	}
	if row["run_id"] != "inspect-01" {
		t.Fatalf("expected run_id inspect-01, got %v", row["run_id"])
	}
}

// TestHandleRunGet verifies one historical run detail view returns per-call detail.
func TestHandleRunGet(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{
		queryResponse: []byte(`{"calls":[
			{"artifact_ref":"github.com/charmbracelet/fang@main","run_id":"inspect-02","call_key":"summary-01","llm_operation":"summary","provider_type":"openai","provider_ref":"openai","model_reported":"gpt-4.1-mini","estimated_cost_usd":0.0012,"target_node_type":"block","target_ids":["block/a"],"recorded_at":"2026-03-31T20:00:00Z"},
			{"artifact_ref":"github.com/charmbracelet/fang@main","run_id":"inspect-02","call_key":"embedding-01","llm_operation":"embedding","provider_type":"openai","provider_ref":"openai","model_reported":"text-embedding-3-small","estimated_cost_usd":0.0002,"target_node_type":"package","target_ids":["pkg/a"],"recorded_at":"2026-03-31T20:00:01Z"}
		]}`),
	}
	server := newTestMCPServer(storage)
	req := mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Arguments: map[string]any{
				"run_id": "inspect-02",
			},
		},
	}
	result, err := server.handleRunGet(context.Background(), req)
	if err != nil {
		t.Fatalf("handleRunGet: %v", err)
	}
	var response map[string]any
	decodeToolJSON(t, result, &response)
	run, ok := response["run"].(map[string]any)
	if !ok {
		t.Fatalf("expected run object, got %#v", response["run"])
	}
	calls, ok := run["calls"].([]any)
	if !ok || len(calls) != 2 {
		t.Fatalf("expected two call rows, got %#v", run["calls"])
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

// TestHandleKeywordSearch_ArtifactScopedOmittedFieldsIncludeSummary verifies artifact-scoped keyword searches default omitted fields to include summary.
func TestHandleKeywordSearch_ArtifactScopedOmittedFieldsIncludeSummary(t *testing.T) {
	storage := &stubStorage{
		queryResponse: []byte(`{"data":{"results":[]}}`),
		loadRepoMetadata: core.ArtifactMetadata{
			ArtifactRef:      core.ArtifactRef{ArtifactID: "repo", Branch: "main"},
			SummaryAvailable: true,
		},
		loadRepoMetadataOK: true,
	}
	server := newTestMCPServer(storage)
	req := mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Arguments: map[string]any{
				"artifact_ref": "repo@main",
				"query":        "logger",
				"node_type":    "block",
			},
		},
	}
	result, err := server.handleKeywordSearch(context.Background(), req)
	if err != nil {
		t.Fatalf("handleKeywordSearch: %v", err)
	}
	var response searchEnvelope
	decodeToolJSON(t, result, &response)
	if got, want := response.Search.KeywordFields, []string{"summary", "docstring", "content"}; strings.Join(got, ",") != strings.Join(want, ",") {
		t.Fatalf("keyword_fields = %v, want %v", got, want)
	}
	if !strings.Contains(storage.lastQuery, "summary") {
		t.Fatalf("expected artifact-scoped default keyword query to include summary clauses, got %s", storage.lastQuery)
	}
}

// TestHandleKeywordSearch_GlobalOmittedFieldsExcludeSummary verifies graph-wide keyword defaults still avoid summary search.
func TestHandleKeywordSearch_GlobalOmittedFieldsExcludeSummary(t *testing.T) {
	storage := &stubStorage{queryResponse: []byte(`{"data":{"results":[]}}`)}
	server := newTestMCPServer(storage)
	req := mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Arguments: map[string]any{
				"query":     "logger",
				"node_type": "block",
			},
		},
	}
	result, err := server.handleKeywordSearch(context.Background(), req)
	if err != nil {
		t.Fatalf("handleKeywordSearch: %v", err)
	}
	var response searchEnvelope
	decodeToolJSON(t, result, &response)
	if got, want := response.Search.KeywordFields, []string{"docstring", "content"}; strings.Join(got, ",") != strings.Join(want, ",") {
		t.Fatalf("keyword_fields = %v, want %v", got, want)
	}
}

// TestHandleKeywordSearch_IncludeTestsWidensVisibilityMetadata verifies keyword search reports the effective widened visibility mode.
func TestHandleKeywordSearch_IncludeTestsWidensVisibilityMetadata(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{queryResponse: []byte(`{"data":{"results":[]}}`)}
	server := newTestMCPServer(storage)
	req := mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Arguments: map[string]any{
				"query":           "logger",
				"fields":          []string{"content"},
				"node_type":       "block",
				"test_mode":       searchTestModeIncludeTests,
				"visibility_mode": searchVisibilityModePublicOnly,
			},
		},
	}
	result, err := server.handleKeywordSearch(context.Background(), req)
	if err != nil {
		t.Fatalf("handleKeywordSearch: %v", err)
	}
	if strings.Contains(storage.lastQuery, `eq(visibility, "public")`) {
		t.Fatalf("expected widened keyword query to drop public-only visibility filter, got %s", storage.lastQuery)
	}
	var response searchEnvelope
	decodeToolJSON(t, result, &response)
	if response.Search.VisibilityMode != searchVisibilityModeIncludePrivate {
		t.Fatalf("expected effective visibility mode %q, got %q", searchVisibilityModeIncludePrivate, response.Search.VisibilityMode)
	}
	if response.Search.TestMode != searchTestModeIncludeTests {
		t.Fatalf("expected test mode %q, got %q", searchTestModeIncludeTests, response.Search.TestMode)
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

// TestHandleVectorSearch_IncludeTestsWidensVisibilityMetadata verifies vector search reports the effective widened visibility mode.
func TestHandleVectorSearch_IncludeTestsWidensVisibilityMetadata(t *testing.T) {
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
				"artifact_ref":    "repo@main",
				"field":           "content",
				"vector":          []float32{0.1, 0.2},
				"limit":           1,
				"test_mode":       searchTestModeIncludeTests,
				"visibility_mode": searchVisibilityModePublicOnly,
			},
		},
	}
	result, err := server.handleVectorSearch(context.Background(), req)
	if err != nil {
		t.Fatalf("handleVectorSearch: %v", err)
	}
	if strings.Contains(storage.lastQuery, `eq(visibility, "public")`) {
		t.Fatalf("expected widened vector query to drop public-only visibility filter, got %s", storage.lastQuery)
	}
	var response searchEnvelope
	decodeToolJSON(t, result, &response)
	if response.Search.VisibilityMode != searchVisibilityModeIncludePrivate {
		t.Fatalf("expected effective visibility mode %q, got %q", searchVisibilityModeIncludePrivate, response.Search.VisibilityMode)
	}
	if response.Search.TestMode != searchTestModeIncludeTests {
		t.Fatalf("expected test mode %q, got %q", searchTestModeIncludeTests, response.Search.TestMode)
	}
}

// TestHandleFindReferences verifies reference queries run.
func TestHandleFindReferences(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{
		queryResponses: [][]byte{
			[]byte(`{"data":{"q":[{"id":"repo/pkg","artifact_ref":"repo@main","branch":"main"}]}}`),
			[]byte(`{"data":{"q":[{"id":"caller/A","artifact_ref":"consumer@main","branch":"main","source_id":"github.com/acme/consumer","parent_id":"consumer/pkg","file_path":"pkg/use.go","block_kind":"func"},{"id":"caller/A","artifact_ref":"consumer@main","branch":"main","source_id":"github.com/acme/consumer","parent_id":"consumer/pkg","file_path":"pkg/use.go","block_kind":"func"},{"id":"caller/B","artifact_ref":"consumer@main","branch":"main","source_id":"github.com/acme/consumer","parent_id":"consumer/pkg","file_path":"pkg/use_test.go","block_kind":"func"}]}}`),
			[]byte(`{"data":{"root":[{"refs":[]}]}}`),
		},
		loadRepoMetadata:   core.ArtifactMetadata{ArtifactRef: core.ArtifactRef{ArtifactID: "repo", Branch: "main"}, SourceID: "github.com/acme/repo", CurrentSnapshot: 7},
		loadRepoMetadataOK: true,
	}
	server := newTestMCPServer(storage)
	req := mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Arguments: map[string]any{
				"artifact_ref": "repo@main",
				"node_id":      "id",
				"node_type":    "block",
				"direction":    "inbound",
				"limit":        3,
			},
		},
	}
	result, err := server.handleFindReferences(context.Background(), req)
	if err != nil {
		t.Fatalf("handleFindReferences: %v", err)
	}
	if len(storage.queries) != 3 {
		t.Fatalf("expected root + scalar refs + legacy fallback queries, got %d", len(storage.queries))
	}
	if !strings.Contains(storage.queries[0], `@filter(eq(artifact_ref, "repo@main") AND eq(branch, "main") AND ((le(snapshot_start, 7) AND ge(snapshot_end, 7)) OR (NOT has(snapshot_start) AND le(version_start, 7) AND ge(version_end, 7))))`) {
		t.Fatalf("expected root query to stay artifact-scoped, got %s", storage.queries[0])
	}
	if !strings.Contains(storage.queries[1], `func: eq(depends_on_ids, "repo/pkg")`) {
		t.Fatalf("expected logical inbound dependency query, got %s", storage.queries[1])
	}
	var response map[string]any
	decodeToolJSON(t, result, &response)
	if response["graph_ref"] != "local" {
		t.Fatalf("expected graph_ref to be local")
	}
	root, ok := response["root"].(map[string]any)
	if !ok || root["id"] != "repo/pkg" {
		t.Fatalf("expected root payload, got %#v", response["root"])
	}
	body, ok := response["response"].(map[string]any)
	if !ok {
		t.Fatalf("expected response payload, got %#v", response["response"])
	}
	if _, ok := body["data"].(map[string]any); !ok {
		t.Fatalf("expected data envelope in response, got %#v", body)
	}
	results, ok := response["results"].([]any)
	if !ok || len(results) != 2 {
		t.Fatalf("expected two deduped refs, got %#v", response["results"])
	}
	dedupe, ok := response["dedupe"].(map[string]any)
	if !ok {
		t.Fatalf("expected dedupe payload, got %#v", response["dedupe"])
	}
	if dedupe["total"] != float64(2) || dedupe["unique"] != float64(2) || dedupe["duplicates"] != float64(0) {
		t.Fatalf("unexpected dedupe payload: %#v", dedupe)
	}
}

// TestHandleFindReferences_SourceTraversalScope verifies refs.find widens edge traversal when requested.
func TestHandleFindReferences_SourceTraversalScope(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{
		queryResponses: [][]byte{
			[]byte(`{"data":{"q":[{"id":"id","artifact_ref":"repo@main","branch":"main"}]}}`),
			[]byte(`{"data":{"q":[]}}`),
		},
		loadRepoMetadata:   core.ArtifactMetadata{ArtifactRef: core.ArtifactRef{ArtifactID: "repo", Branch: "main"}, SourceID: "github.com/acme/repo", CurrentSnapshot: 7},
		loadRepoMetadataOK: true,
	}
	server := newTestMCPServer(storage)
	req := mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Arguments: map[string]any{
				"artifact_ref":    "repo@main",
				"node_id":         "id",
				"node_type":       "block",
				"direction":       "inbound",
				"traversal_scope": "source",
				"limit":           1,
			},
		},
	}
	if _, err := server.handleFindReferences(context.Background(), req); err != nil {
		t.Fatalf("handleFindReferences: %v", err)
	}
	if len(storage.queries) != 3 {
		t.Fatalf("expected root + scalar refs + legacy fallback queries, got %d", len(storage.queries))
	}
	if !strings.Contains(storage.queries[1], `func: eq(depends_on_ids, "id"), first: 1`) {
		t.Fatalf("expected logical inbound dependency query, got %s", storage.queries[1])
	}
	if !strings.Contains(storage.queries[2], `refs: ~code.depends_on (first: 1) @filter(eq(source_id, "github.com/acme/repo") AND eq(branch, "main") AND ((le(snapshot_start, 7) AND ge(snapshot_end, 7)) OR (NOT has(snapshot_start) AND le(version_start, 7) AND ge(version_end, 7))))`) {
		t.Fatalf("expected legacy fallback dependency query, got %s", storage.queries[2])
	}
	if !strings.Contains(storage.queries[1], `eq(source_id, "github.com/acme/repo") AND eq(branch, "main") AND ((le(snapshot_start, 7) AND ge(snapshot_end, 7)) OR (NOT has(snapshot_start) AND le(version_start, 7) AND ge(version_end, 7)))`) {
		t.Fatalf("expected source-scoped traversal, got %s", storage.queries[1])
	}
}

// TestHandleFindReferences_DefaultInboundPackageScope verifies inbound package refs honor the selected snapshot even for widened traversal.
func TestHandleFindReferences_DefaultInboundPackageScope(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{
		queryResponses: [][]byte{
			[]byte(`{"data":{"q":[{"id":"repo/pkg","artifact_ref":"repo@main","branch":"main"}]}}`),
			[]byte(`{"data":{"q":[]}}`),
		},
		loadRepoMetadata:   core.ArtifactMetadata{ArtifactRef: core.ArtifactRef{ArtifactID: "repo", Branch: "main"}, SourceID: "github.com/acme/repo", CurrentSnapshot: 7},
		loadRepoMetadataOK: true,
	}
	server := newTestMCPServer(storage)
	req := mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Arguments: map[string]any{
				"artifact_ref": "repo@main",
				"node_id":      "repo/pkg",
				"node_type":    "package",
				"direction":    "inbound",
				"limit":        1,
			},
		},
	}
	if _, err := server.handleFindReferences(context.Background(), req); err != nil {
		t.Fatalf("handleFindReferences: %v", err)
	}
	if len(storage.queries) != 3 {
		t.Fatalf("expected root + scalar refs + legacy fallback queries, got %d", len(storage.queries))
	}
	if !strings.Contains(storage.queries[1], `func: eq(deps_package, "repo/pkg"), first: 1`) {
		t.Fatalf("expected logical inbound package query, got %s", storage.queries[1])
	}
	if !strings.Contains(storage.queries[1], `le(snapshot_start, 7) AND ge(snapshot_end, 7)`) {
		t.Fatalf("expected inbound package refs to honor snapshot filters, got %s", storage.queries[1])
	}
	if !strings.Contains(storage.queries[2], `refs: ~code.depends_on_package (first: 1)`) {
		t.Fatalf("expected legacy fallback package query, got %s", storage.queries[2])
	}
	if strings.Contains(storage.queries[2], `@filter()`) {
		t.Fatalf("expected legacy fallback package query to omit empty filters, got %s", storage.queries[2])
	}
}

// TestHandleGraphNav verifies graph navigation queries run.
func TestHandleGraphNav(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{
		queryResponses: [][]byte{
			[]byte(`{"data":{"q":[{"id":"id","artifact_ref":"repo@main","branch":"main","tail_symbol":"Root","visibility":"public","internal":false,"is_test":false,"contains_ids":["child-a","child-b"]}]}}`),
			[]byte(`{"data":{"q":[{"id":"child-a","artifact_ref":"repo@main","branch":"main","tail_symbol":"Alpha","visibility":"private","internal":true,"is_test":true},{"id":"child-b","artifact_ref":"repo@main","branch":"main","tail_symbol":"Beta","visibility":"public","internal":false,"is_test":false}]}}`),
			[]byte(`{"data":{"q":[]}}`),
			[]byte(`{"data":{"q":[]}}`),
		},
		loadRepoMetadata:   core.ArtifactMetadata{ArtifactRef: core.ArtifactRef{ArtifactID: "repo", Branch: "main"}, SourceID: "github.com/acme/repo", CurrentSnapshot: 7},
		loadRepoMetadataOK: true,
	}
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
	if len(storage.queries) != 2 {
		t.Fatalf("expected root + one logical expansion query, got %d", len(storage.queries))
	}
	var response map[string]any
	decodeToolJSON(t, result, &response)
	if response["graph_ref"] != "local" {
		t.Fatalf("expected graph_ref to be local")
	}
	body, ok := response["response"].(map[string]any)
	if !ok {
		t.Fatalf("expected response payload, got %#v", response["response"])
	}
	data, ok := body["data"].(map[string]any)
	if !ok {
		t.Fatalf("expected data envelope, got %#v", body)
	}
	if _, ok := data["nav"].([]any); !ok {
		t.Fatalf("expected nav list in response data, got %#v", data)
	}
	results, ok := response["results"].([]any)
	if !ok || len(results) != 3 {
		t.Fatalf("expected root and both children despite limit=1, got %#v", response["results"])
	}
	resultsByID := make(map[string]map[string]any, len(results))
	for _, result := range results {
		row, ok := result.(map[string]any)
		if !ok {
			t.Fatalf("expected map result, got %#v", result)
		}
		id, _ := row["id"].(string)
		resultsByID[id] = row
	}
	root, ok := resultsByID["id"]
	if !ok {
		t.Fatalf("expected root traversal result, got %#v", resultsByID)
	}
	if root["tail_symbol"] != "Root" || root["visibility"] != "public" {
		t.Fatalf("expected root traversal metadata, got %#v", root)
	}
	child, ok := resultsByID["child-a"]
	if !ok {
		t.Fatalf("expected child traversal result, got %#v", resultsByID)
	}
	if child["tail_symbol"] != "Alpha" || child["visibility"] != "private" || child["internal"] != true || child["is_test"] != true {
		t.Fatalf("expected child traversal metadata, got %#v", child)
	}
}

// TestHandleGraphNav_CanonicalEdge verifies canonical predicate names are accepted.
func TestHandleGraphNav_CanonicalEdge(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{
		queryResponses: [][]byte{
			[]byte(`{"data":{"q":[{"id":"id","artifact_ref":"repo@main","branch":"main","contains_ids":["child"]}]}}`),
			[]byte(`{"data":{"q":[{"id":"child","artifact_ref":"repo@main","branch":"main"}]}}`),
		},
		loadRepoMetadata:   core.ArtifactMetadata{ArtifactRef: core.ArtifactRef{ArtifactID: "repo", Branch: "main"}, SourceID: "github.com/acme/repo", CurrentSnapshot: 7},
		loadRepoMetadataOK: true,
	}
	server := newTestMCPServer(storage)
	req := mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Arguments: map[string]any{
				"artifact_ref": "repo@main",
				"node_id":      "id",
				"edge":         "code.contains",
				"direction":    "outbound",
				"depth":        1,
				"limit":        1,
			},
		},
	}
	if _, err := server.handleGraphNav(context.Background(), req); err != nil {
		t.Fatalf("handleGraphNav: %v", err)
	}
	if len(storage.queries) < 2 {
		t.Fatalf("expected root + expansion query, got %#v", storage.queries)
	}
	if !strings.Contains(storage.queries[1], `eq(id, "child")`) {
		t.Fatalf("expected canonical edge traversal to resolve logical child ids, got %#v", storage.queries)
	}
}

// TestHandleGraphNav_MixedOutboundFallback verifies outbound nav unions scalar and legacy edge IDs during mixed rollout.
func TestHandleGraphNav_MixedOutboundFallback(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{
		queryResponses: [][]byte{
			[]byte(`{"data":{"q":[{"id":"id","artifact_ref":"repo@main","branch":"main","contains_ids":["child-a"],"code.contains":[{"id":"child-b"}]}]}}`),
			[]byte(`{"data":{"q":[{"id":"child-a","artifact_ref":"repo@main","branch":"main"},{"id":"child-b","artifact_ref":"repo@main","branch":"main"}]}}`),
		},
		loadRepoMetadata:   core.ArtifactMetadata{ArtifactRef: core.ArtifactRef{ArtifactID: "repo", Branch: "main"}, SourceID: "github.com/acme/repo", CurrentSnapshot: 7},
		loadRepoMetadataOK: true,
	}
	server := newTestMCPServer(storage)
	req := mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Arguments: map[string]any{
				"artifact_ref": "repo@main",
				"node_id":      "id",
				"edge":         "contains",
				"direction":    "outbound",
				"depth":        1,
				"limit":        1,
			},
		},
	}
	result, err := server.handleGraphNav(context.Background(), req)
	if err != nil {
		t.Fatalf("handleGraphNav: %v", err)
	}
	if len(storage.queries) != 2 {
		t.Fatalf("expected root + one expansion query, got %d", len(storage.queries))
	}
	if !strings.Contains(storage.queries[1], `eq(id, "child-a")`) || !strings.Contains(storage.queries[1], `eq(id, "child-b")`) {
		t.Fatalf("expected logical expansion query to union scalar and legacy child ids, got %s", storage.queries[1])
	}
	var response map[string]any
	decodeToolJSON(t, result, &response)
	results, ok := response["results"].([]any)
	if !ok || len(results) != 3 {
		t.Fatalf("expected root plus both mixed-fallback children, got %#v", response["results"])
	}
}

// TestHandleNodeFull verifies node expansion queries run.
func TestHandleNodeFull(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{
		queryResponses: [][]byte{
			[]byte(`{"data":{"q":[{"id":"id","artifact_ref":"repo@main","branch":"main","contains_ids":["child"],"deps_project":["dep/block"],"deps_package":["dep/pkg"],"defines_value_of_id":"type/id"}]}}`),
			[]byte(`{"data":{"node":[{"id":"id","artifact_ref":"repo@main","branch":"main","summary":"summary"}]}}`),
			[]byte(`{"data":{"q":[{"id":"type/id","artifact_ref":"repo@main","branch":"main"}]}}`),
			[]byte(`{"data":{"q":[{"id":"caller","artifact_ref":"repo@main","branch":"main"}]}}`),
			[]byte(`{"data":{"root":[{"refs":[]}]}}`),
			[]byte(`{"data":{"q":[{"id":"pkgcaller","artifact_ref":"repo@main","branch":"main"}]}}`),
			[]byte(`{"data":{"root":[{"refs":[]}]}}`),
			[]byte(`{"data":{"q":[{"id":"container","artifact_ref":"repo@main","branch":"main"}]}}`),
			[]byte(`{"data":{"root":[{"refs":[]}]}}`),
			[]byte(`{"data":{"q":[{"id":"child","artifact_ref":"repo@main","branch":"main"}]}}`),
			[]byte(`{"data":{"q":[{"id":"dep/block","artifact_ref":"repo@main","branch":"main"}]}}`),
			[]byte(`{"data":{"q":[{"id":"dep/pkg","artifact_ref":"repo@main","branch":"main"}]}}`),
		},
		loadRepoMetadata:   core.ArtifactMetadata{ArtifactRef: core.ArtifactRef{ArtifactID: "repo", Branch: "main"}},
		loadRepoMetadataOK: true,
	}
	server := newTestMCPServer(storage)
	req := mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Arguments: map[string]any{
				"artifact_ref":    "repo@main",
				"node_id":         "id",
				"traversal_scope": "global",
				"limit":           1,
			},
		},
	}
	result, err := server.handleNodeFull(context.Background(), req)
	if err != nil {
		t.Fatalf("handleNodeFull: %v", err)
	}
	if len(storage.queries) != 11 {
		t.Fatalf("expected root + logical node_full queries including legacy fallback checks, got %d", len(storage.queries))
	}
	var response map[string]any
	decodeToolJSON(t, result, &response)
	if response["graph_ref"] != "local" {
		t.Fatalf("expected graph_ref to be local")
	}
	body, ok := response["response"].(map[string]any)
	if !ok {
		t.Fatalf("expected response payload, got %#v", response["response"])
	}
	data, ok := body["data"].(map[string]any)
	if !ok {
		t.Fatalf("expected data payload, got %#v", body)
	}
	nodes, ok := data["node"].([]any)
	if !ok || len(nodes) != 1 {
		t.Fatalf("expected one node payload, got %#v", data["node"])
	}
	root, ok := nodes[0].(map[string]any)
	if !ok {
		t.Fatalf("expected node object, got %#v", nodes[0])
	}
	if _, ok := root["callers"]; !ok {
		t.Fatalf("expected logical callers in node payload, got %#v", root)
	}
}

// TestRedactNodeFullResponse_ReplacesEmbeddingsWithPresenceMetadata verifies normal detail mode keeps embedding state without exposing raw vectors.
func TestRedactNodeFullResponse_ReplacesEmbeddingsWithPresenceMetadata(t *testing.T) {
	t.Parallel()

	raw := []byte(`{"data":{"node":[{"id":"id","summary_embedding":[1,2,3],"content_embedding":[4,5],"docstring_embedding":[]}]}}`)
	filtered, err := redactNodeFullResponse(raw, core.ArtifactMetadata{
		SummaryAvailable: true,
		EmbeddingMode:    core.EmbeddingModeSummaryContentDocstring,
	})
	if err != nil {
		t.Fatalf("redactNodeFullResponse: %v", err)
	}
	var payload map[string]any
	if err := json.Unmarshal(filtered, &payload); err != nil {
		t.Fatalf("json.Unmarshal: %v", err)
	}
	node := payload["data"].(map[string]any)["node"].([]any)[0].(map[string]any)
	if _, ok := node["summary_embedding"]; ok {
		t.Fatalf("expected summary_embedding to be removed, got %#v", node)
	}
	if node["summary_embedding_present"] != true {
		t.Fatalf("summary_embedding_present = %#v, want true", node["summary_embedding_present"])
	}
	if node["summary_embedding_dimensions"] != float64(3) {
		t.Fatalf("summary_embedding_dimensions = %#v, want 3", node["summary_embedding_dimensions"])
	}
	if node["content_embedding_present"] != true {
		t.Fatalf("content_embedding_present = %#v, want true", node["content_embedding_present"])
	}
	if node["content_embedding_dimensions"] != float64(2) {
		t.Fatalf("content_embedding_dimensions = %#v, want 2", node["content_embedding_dimensions"])
	}
	if node["docstring_embedding_present"] != false {
		t.Fatalf("docstring_embedding_present = %#v, want false", node["docstring_embedding_present"])
	}
	if _, ok := node["docstring_embedding_dimensions"]; ok {
		t.Fatalf("did not expect docstring embedding dimensions for empty vector, got %#v", node["docstring_embedding_dimensions"])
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
	if edge, err := normalizeNavEdge("contains"); err != nil || edge != "code.contains" {
		t.Fatalf("normalizeNavEdge contains = %q, %v", edge, err)
	}
	if edge, err := normalizeNavEdge("code.depends_on_package"); err != nil || edge != "code.depends_on_package" {
		t.Fatalf("normalizeNavEdge code.depends_on_package = %q, %v", edge, err)
	}
	if _, err := normalizeNavEdge("unknown"); err == nil {
		t.Fatalf("expected unknown edge error")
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

// TestActiveSnapshotForMetadata verifies query helpers prefer activated snapshots and fall back to ingest snapshots.
func TestActiveSnapshotForMetadata(t *testing.T) {
	t.Parallel()
	if got := activeSnapshotForMetadata(core.ArtifactMetadata{CurrentSnapshot: 4, IngestSnapshot: 7}); got != 4 {
		t.Fatalf("activeSnapshotForMetadata current = %d, want 4", got)
	}
	if got := activeSnapshotForMetadata(core.ArtifactMetadata{IngestSnapshot: 7}); got != 7 {
		t.Fatalf("activeSnapshotForMetadata ingest = %d, want 7", got)
	}
	if got := activeSnapshotForMetadata(core.ArtifactMetadata{}); got != 0 {
		t.Fatalf("activeSnapshotForMetadata empty = %d, want 0", got)
	}
}

// TestNormalizeTraversalScope verifies unsupported scope values fall back deterministically.
func TestNormalizeTraversalScope(t *testing.T) {
	t.Parallel()
	if got := normalizeTraversalScope("", traversalScopeArtifact); got != traversalScopeArtifact {
		t.Fatalf("normalizeTraversalScope empty = %q, want artifact", got)
	}
	if got := normalizeTraversalScope("source", traversalScopeArtifact); got != traversalScopeSource {
		t.Fatalf("normalizeTraversalScope source = %q, want source", got)
	}
	if got := normalizeTraversalScope("weird", traversalScopeArtifact); got != traversalScopeArtifact {
		t.Fatalf("normalizeTraversalScope weird = %q, want artifact fallback", got)
	}
}

// TestNormalizeKeywordFields_Invalid verifies invalid field errors.
func TestNormalizeKeywordFields_Invalid(t *testing.T) {
	t.Parallel()
	if _, err := normalizeKeywordFields([]string{"nope"}, false); err == nil {
		t.Fatalf("expected unknown field error")
	}
}

// TestNormalizeKeywordFields_Defaults verifies scope-aware keyword defaulting.
func TestNormalizeKeywordFields_Defaults(t *testing.T) {
	if got, err := normalizeKeywordFields(nil, true); err != nil {
		t.Fatalf("artifact normalizeKeywordFields: %v", err)
	} else if strings.Join(got, ",") != "summary,docstring,content" {
		t.Fatalf("artifact defaults = %v, want [summary docstring content]", got)
	}
	if got, err := normalizeKeywordFields(nil, false); err != nil {
		t.Fatalf("global normalizeKeywordFields: %v", err)
	} else if strings.Join(got, ",") != "docstring,content" {
		t.Fatalf("global defaults = %v, want [docstring content]", got)
	}
}
