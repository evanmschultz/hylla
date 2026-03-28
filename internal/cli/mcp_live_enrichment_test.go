//go:build llm_live
// +build llm_live

// Package cli provides live MCP enrichment tests.
package cli

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"

	dgraphstore "github.com/evanmschultz/hylla/internal/adapters/storage/dgraph"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/testutil"
	"github.com/mark3labs/mcp-go/mcp"
)

const (
	// liveEmbeddingTimeout caps each live ingest run to avoid hanging the suite.
	liveEmbeddingTimeout = 6 * time.Minute
	// rootSentinelToken is the deterministic token stored in the root fixture module for live tests.
	rootSentinelToken = "HYLLA_SENTINEL_TOKEN_V1"
	// codecSentinelToken is the deterministic token stored in the nested codec fixture module for live tests.
	codecSentinelToken = "HYLLA_CODEC_SENTINEL_TOKEN_V1"
	// xClockSentinelToken is the deterministic token stored in the nested x/clock fixture module for live tests.
	xClockSentinelToken = "HYLLA_X_CLOCK_SENTINEL_TOKEN_V1"
)

// TestMCP_LiveEmbeddings_VectorSearch validates embedding ingest + vector search via MCP.
func TestMCP_LiveEmbeddings_VectorSearch(t *testing.T) {
	requireLiveLLM(t)
	requireGopls(t)

	ctx, cancel := context.WithTimeout(context.Background(), liveEmbeddingTimeout)
	defer cancel()

	_, addr := testutil.StartDgraphContainer(t, dgraphImageMulti)
	server := newLiveMCPServer(t, addr)

	repoDir := cloneFixtureModuleDir(t, ctx, "hylla-fixture-go-2", ".")
	repoRef := mustRepoRefForFixture(t, repoDir)
	sentinelID := fmt.Sprintf("%s/pkg/ping/Sentinel", repoRef.ArtifactID)

	runMCPIngest(t, ctx, server, ingestArgs{
		GraphRef:       "local",
		SourceDir:      repoDir,
		ArtifactID:     repoRef.ArtifactID,
		Branch:         repoRef.Branch,
		EnrichmentMode: core.EnrichmentModeEmbeddingsOnly,
	})

	block, err := loadBlockEmbeddings(ctx, server, "local", repoRef.String(), sentinelID)
	if err != nil {
		t.Fatalf("load embeddings: %v", err)
	}
	if len(block.ContentEmbedding) == 0 {
		t.Fatalf("expected content embeddings for %q", sentinelID)
	}

	results, err := runVectorSearch(ctx, server, "local", repoRef.String(), rootSentinelToken)
	if err != nil {
		t.Fatalf("vector search: %v", err)
	}
	if len(results) == 0 {
		t.Fatalf("expected vector results, got none")
	}
	if !containsResultIDWithPrefix(results, repoRef.ArtifactID+"/pkg/ping/") {
		t.Fatalf("expected results to include a root ping block for %q, got %+v", repoRef.String(), results)
	}
	assertAllResultArtifactRefs(t, results, repoRef.String())

	meta, err := loadRepoMetadata(ctx, server, "local", repoRef.String())
	if err != nil {
		t.Fatalf("load artifact metadata: %v", err)
	}
	if meta.SummaryAvailable {
		t.Fatalf("expected summaries disabled for embeddings-only ingest")
	}
	if meta.EmbeddingMode != core.EmbeddingModeContentDocstring {
		t.Fatalf("expected embedding_mode %q, got %q", core.EmbeddingModeContentDocstring, meta.EmbeddingMode)
	}
	expectedEmbeddingModel := resolveEmbeddingModel(inspectOptions{}, server.config)
	if strings.TrimSpace(expectedEmbeddingModel) == "" {
		t.Fatalf("embedding model is empty")
	}
	if meta.EmbeddingModel != expectedEmbeddingModel {
		t.Fatalf("expected embedding_model %q, got %q", expectedEmbeddingModel, meta.EmbeddingModel)
	}
}

// TestMCP_LiveEmbeddings_VectorSearch_NestedModule validates embedding ingest + vector search for one nested module artifact.
func TestMCP_LiveEmbeddings_VectorSearch_NestedModule(t *testing.T) {
	requireLiveLLM(t)
	requireGopls(t)

	ctx, cancel := context.WithTimeout(context.Background(), liveEmbeddingTimeout)
	defer cancel()

	_, addr := testutil.StartDgraphContainer(t, dgraphImageMulti)
	server := newLiveMCPServer(t, addr)

	repoDir := cloneFixtureModuleDir(t, ctx, "hylla-fixture-go-2", "codec")
	repoRef := mustRepoRefForFixture(t, repoDir)
	sentinelID := fmt.Sprintf("%s/pkg/label/Sentinel", repoRef.ArtifactID)

	runMCPIngest(t, ctx, server, ingestArgs{
		GraphRef:       "local",
		SourceDir:      repoDir,
		ArtifactID:     repoRef.ArtifactID,
		Branch:         repoRef.Branch,
		EnrichmentMode: core.EnrichmentModeEmbeddingsOnly,
	})

	block, err := loadBlockEmbeddings(ctx, server, "local", repoRef.String(), sentinelID)
	if err != nil {
		t.Fatalf("load embeddings: %v", err)
	}
	if len(block.ContentEmbedding) == 0 {
		t.Fatalf("expected content embeddings for %q", sentinelID)
	}

	results, err := runVectorSearch(ctx, server, "local", repoRef.String(), codecSentinelToken)
	if err != nil {
		t.Fatalf("vector search: %v", err)
	}
	if len(results) == 0 {
		t.Fatalf("expected vector results, got none")
	}
	if !containsResultIDWithPrefix(results, repoRef.ArtifactID+"/pkg/label/") {
		t.Fatalf("expected results to include a codec label block for %q, got %+v", repoRef.String(), results)
	}
	assertAllResultArtifactRefs(t, results, repoRef.String())
}

// TestMCP_LiveEmbeddings_VectorSearch_MultiSegmentNestedModule validates embedding ingest + vector search for the x/clock module.
func TestMCP_LiveEmbeddings_VectorSearch_MultiSegmentNestedModule(t *testing.T) {
	requireLiveLLM(t)
	requireGopls(t)

	ctx, cancel := context.WithTimeout(context.Background(), liveEmbeddingTimeout)
	defer cancel()

	_, addr := testutil.StartDgraphContainer(t, dgraphImageMulti)
	server := newLiveMCPServer(t, addr)

	repoDir := cloneFixtureModuleDir(t, ctx, "hylla-fixture-go-2", "x/clock")
	repoRef := mustRepoRefForFixture(t, repoDir)
	sentinelID := fmt.Sprintf("%s/pkg/frozen/Sentinel", repoRef.ArtifactID)

	runMCPIngest(t, ctx, server, ingestArgs{
		GraphRef:       "local",
		SourceDir:      repoDir,
		ArtifactID:     repoRef.ArtifactID,
		Branch:         repoRef.Branch,
		EnrichmentMode: core.EnrichmentModeEmbeddingsOnly,
	})

	block, err := loadBlockEmbeddings(ctx, server, "local", repoRef.String(), sentinelID)
	if err != nil {
		t.Fatalf("load embeddings: %v", err)
	}
	if len(block.ContentEmbedding) == 0 {
		t.Fatalf("expected content embeddings for %q", sentinelID)
	}

	results, err := runVectorSearch(ctx, server, "local", repoRef.String(), xClockSentinelToken)
	if err != nil {
		t.Fatalf("vector search: %v", err)
	}
	if len(results) == 0 {
		t.Fatalf("expected vector results, got none")
	}
	if !containsResultIDWithPrefix(results, repoRef.ArtifactID+"/pkg/frozen/") {
		t.Fatalf("expected results to include an x/clock frozen block for %q, got %+v", repoRef.String(), results)
	}
	assertAllResultArtifactRefs(t, results, repoRef.String())
}

// TestMCP_LiveEmbeddings_VectorSearch_SharedGraphScopesArtifacts validates vector search stays artifact-scoped when sibling modules share one graph.
func TestMCP_LiveEmbeddings_VectorSearch_SharedGraphScopesArtifacts(t *testing.T) {
	requireLiveLLM(t)
	requireGopls(t)

	ctx, cancel := context.WithTimeout(context.Background(), liveEmbeddingTimeout)
	defer cancel()

	_, addr := testutil.StartDgraphContainer(t, dgraphImageMulti)
	server := newLiveMCPServer(t, addr)

	modules := []struct {
		subdir    string
		queryText string
		idPrefix  string
	}{
		{subdir: ".", queryText: rootSentinelToken, idPrefix: "/pkg/ping/"},
		{subdir: "codec", queryText: codecSentinelToken, idPrefix: "/pkg/label/"},
		{subdir: "x/clock", queryText: xClockSentinelToken, idPrefix: "/pkg/frozen/"},
	}
	type ingestedModule struct {
		repoRef   core.ArtifactRef
		queryText string
		idPrefix  string
	}
	ingested := make([]ingestedModule, 0, len(modules))
	for _, module := range modules {
		repoDir := cloneFixtureModuleDir(t, ctx, "hylla-fixture-go-2", module.subdir)
		repoRef := mustRepoRefForFixture(t, repoDir)
		runMCPIngest(t, ctx, server, ingestArgs{
			GraphRef:       "local",
			SourceDir:      repoDir,
			ArtifactID:     repoRef.ArtifactID,
			Branch:         repoRef.Branch,
			EnrichmentMode: core.EnrichmentModeEmbeddingsOnly,
		})
		ingested = append(ingested, ingestedModule{
			repoRef:   repoRef,
			queryText: module.queryText,
			idPrefix:  repoRef.ArtifactID + module.idPrefix,
		})
	}

	for _, module := range ingested {
		results, err := runVectorSearch(ctx, server, "local", module.repoRef.String(), module.queryText)
		if err != nil {
			t.Fatalf("vector search for %s: %v", module.repoRef.String(), err)
		}
		if len(results) == 0 {
			t.Fatalf("expected vector results for %s, got none", module.repoRef.String())
		}
		if !containsResultIDWithPrefix(results, module.idPrefix) {
			t.Fatalf("expected results to include an in-scope block with prefix %q for %s, got %+v", module.idPrefix, module.repoRef.String(), results)
		}
		assertAllResultArtifactRefs(t, results, module.repoRef.String())
	}
}

// TestMCP_LiveSummary_Deterministic validates summary generation + embeddings via MCP.
func TestMCP_LiveSummary_Deterministic(t *testing.T) {
	requireLiveLLM(t)
	requireGopls(t)

	ctx, cancel := context.WithTimeout(context.Background(), liveEmbeddingTimeout)
	defer cancel()

	_, addr := testutil.StartDgraphContainer(t, dgraphImageMulti)
	server := newLiveMCPServer(t, addr)

	repoDir := cloneFixtureModuleDir(t, ctx, "hylla-fixture-go-2", ".")
	repoRef := mustRepoRefForFixture(t, repoDir)
	sentinelID := fmt.Sprintf("%s/pkg/ping/Sentinel", repoRef.ArtifactID)

	runMCPIngest(t, ctx, server, ingestArgs{
		GraphRef:       "local",
		SourceDir:      repoDir,
		ArtifactID:     repoRef.ArtifactID,
		Branch:         repoRef.Branch,
		EnrichmentMode: core.EnrichmentModeFull,
	})

	summary, err := loadBlockSummary(ctx, server, "local", repoRef.String(), sentinelID)
	if err != nil {
		t.Fatalf("load summary: %v", err)
	}
	if strings.TrimSpace(summary.Summary) == "" {
		t.Fatalf("expected summary text for %q", sentinelID)
	}
	if !containsAnyToken(summary.Summary, []string{rootSentinelToken, "SentinelToken", "Sentinel"}) {
		t.Fatalf("expected summary to include sentinel tokens, got %q", summary.Summary)
	}
	if len(summary.SummaryEmbedding) == 0 {
		t.Fatalf("expected summary embeddings for %q", sentinelID)
	}

	meta, err := loadRepoMetadata(ctx, server, "local", repoRef.String())
	if err != nil {
		t.Fatalf("load artifact metadata: %v", err)
	}
	if !meta.SummaryAvailable {
		t.Fatalf("expected summaries enabled for full ingest")
	}
	if meta.EmbeddingMode != core.EmbeddingModeSummaryContentDocstring {
		t.Fatalf("expected embedding_mode %q, got %q", core.EmbeddingModeSummaryContentDocstring, meta.EmbeddingMode)
	}
	expectedEmbeddingModel := resolveEmbeddingModel(inspectOptions{}, server.config)
	if strings.TrimSpace(expectedEmbeddingModel) == "" {
		t.Fatalf("embedding model is empty")
	}
	if meta.EmbeddingModel != expectedEmbeddingModel {
		t.Fatalf("expected embedding_model %q, got %q", expectedEmbeddingModel, meta.EmbeddingModel)
	}
}

// TestMCP_LiveSummary_Deterministic_NestedModule validates summary generation + embeddings for one nested fixture module.
func TestMCP_LiveSummary_Deterministic_NestedModule(t *testing.T) {
	requireLiveLLM(t)
	requireGopls(t)

	ctx, cancel := context.WithTimeout(context.Background(), liveEmbeddingTimeout)
	defer cancel()

	_, addr := testutil.StartDgraphContainer(t, dgraphImageMulti)
	server := newLiveMCPServer(t, addr)

	repoDir := cloneFixtureModuleDir(t, ctx, "hylla-fixture-go-2", "codec")
	repoRef := mustRepoRefForFixture(t, repoDir)
	sentinelID := fmt.Sprintf("%s/pkg/label/Sentinel", repoRef.ArtifactID)

	runMCPIngest(t, ctx, server, ingestArgs{
		GraphRef:       "local",
		SourceDir:      repoDir,
		ArtifactID:     repoRef.ArtifactID,
		Branch:         repoRef.Branch,
		EnrichmentMode: core.EnrichmentModeFull,
	})

	summary, err := loadBlockSummary(ctx, server, "local", repoRef.String(), sentinelID)
	if err != nil {
		t.Fatalf("load summary: %v", err)
	}
	if strings.TrimSpace(summary.Summary) == "" {
		t.Fatalf("expected summary text for %q", sentinelID)
	}
	if !containsAnyToken(summary.Summary, []string{codecSentinelToken, "Codec", "Sentinel"}) {
		t.Fatalf("expected summary to include codec sentinel tokens, got %q", summary.Summary)
	}
	if len(summary.SummaryEmbedding) == 0 {
		t.Fatalf("expected summary embeddings for %q", sentinelID)
	}

	meta, err := loadRepoMetadata(ctx, server, "local", repoRef.String())
	if err != nil {
		t.Fatalf("load artifact metadata: %v", err)
	}
	if !meta.SummaryAvailable {
		t.Fatalf("expected summaries enabled for full ingest")
	}
	if meta.EmbeddingMode != core.EmbeddingModeSummaryContentDocstring {
		t.Fatalf("expected embedding_mode %q, got %q", core.EmbeddingModeSummaryContentDocstring, meta.EmbeddingMode)
	}
	expectedEmbeddingModel := resolveEmbeddingModel(inspectOptions{}, server.config)
	if strings.TrimSpace(expectedEmbeddingModel) == "" {
		t.Fatalf("embedding model is empty")
	}
	if meta.EmbeddingModel != expectedEmbeddingModel {
		t.Fatalf("expected embedding_model %q, got %q", expectedEmbeddingModel, meta.EmbeddingModel)
	}
}

// TestMCP_LiveSummary_Deterministic_MultiSegmentNestedModule validates summary generation + embeddings for the x/clock fixture module.
func TestMCP_LiveSummary_Deterministic_MultiSegmentNestedModule(t *testing.T) {
	requireLiveLLM(t)
	requireGopls(t)

	ctx, cancel := context.WithTimeout(context.Background(), liveEmbeddingTimeout)
	defer cancel()

	_, addr := testutil.StartDgraphContainer(t, dgraphImageMulti)
	server := newLiveMCPServer(t, addr)

	repoDir := cloneFixtureModuleDir(t, ctx, "hylla-fixture-go-2", "x/clock")
	repoRef := mustRepoRefForFixture(t, repoDir)
	sentinelID := fmt.Sprintf("%s/pkg/frozen/Sentinel", repoRef.ArtifactID)

	runMCPIngest(t, ctx, server, ingestArgs{
		GraphRef:       "local",
		SourceDir:      repoDir,
		ArtifactID:     repoRef.ArtifactID,
		Branch:         repoRef.Branch,
		EnrichmentMode: core.EnrichmentModeFull,
	})

	summary, err := loadBlockSummary(ctx, server, "local", repoRef.String(), sentinelID)
	if err != nil {
		t.Fatalf("load summary: %v", err)
	}
	if strings.TrimSpace(summary.Summary) == "" {
		t.Fatalf("expected summary text for %q", sentinelID)
	}
	if !containsAnyToken(summary.Summary, []string{xClockSentinelToken, "SentinelToken", "Sentinel"}) {
		t.Fatalf("expected summary to include sentinel tokens, got %q", summary.Summary)
	}
	if len(summary.SummaryEmbedding) == 0 {
		t.Fatalf("expected summary embeddings for %q", sentinelID)
	}
}

// requireLiveLLM skips the test unless live LLM execution is enabled.
func requireLiveLLM(t *testing.T) {
	t.Helper()
	if strings.TrimSpace(os.Getenv(liveLLMEnv)) == "" {
		t.Skip("HYLLA_LLM_LIVE not set; skipping live MCP tests")
	}
}

// requireGopls skips the test when gopls is unavailable.
func requireGopls(t *testing.T) {
	t.Helper()
	if _, err := exec.LookPath("gopls"); err != nil {
		t.Skipf("gopls not installed: %v", err)
	}
}

// cloneFixtureModuleDir clones one fixture repo and returns the requested module root inside the cloned copy.
func cloneFixtureModuleDir(t *testing.T, ctx context.Context, fixtureName string, relativePath string) string {
	t.Helper()

	sourceRepo := testutil.RequireFixtureRepoPath(t, fixtureName)
	clonedRepo := cloneFixtureRepoInto(t, ctx, sourceRepo, filepath.Join(t.TempDir(), filepath.Base(sourceRepo)))
	trimmedRelativePath := strings.Trim(filepath.ToSlash(relativePath), "/")
	if trimmedRelativePath == "" || trimmedRelativePath == "." {
		return clonedRepo
	}
	return filepath.Join(clonedRepo, filepath.FromSlash(trimmedRelativePath))
}

// newLiveMCPServer builds an MCP server wired to the provided Dgraph address.
func newLiveMCPServer(t *testing.T, addr string) *mcpServer {
	t.Helper()

	schemaPath := filepath.Join("..", "..", "resources", "schema", "dgraph_v25.dql")
	schema, err := dgraphstore.LoadSchemaFile(schemaPath)
	if err != nil {
		t.Fatalf("load schema: %v", err)
	}

	config, err := ResolveConfig(GlobalOptions{})
	if err != nil {
		t.Fatalf("resolve config: %v", err)
	}
	config.Dgraph.Addr = addr
	config.Graphs = core.GraphRegistry{
		"local": {Backend: "dgraph", Addr: addr},
	}
	config.MCP.DefaultGraph = "local"
	strict := true
	config.MCP.StrictGraphRef = &strict
	disable := false
	config.MCP.DiscoverRepoGraph = &disable
	config.MCP.DiscoverLocalGraphs = &disable

	server, err := newMCPServer(&stubLogger{}, nil, config, schema, GlobalOptions{})
	if err != nil {
		t.Fatalf("new MCP server: %v", err)
	}
	t.Cleanup(func() {
		if err := server.close(); err != nil {
			t.Logf("close mcp server resources: %v", err)
		}
	})
	return server
}

// runMCPIngest invokes the MCP ingest tool and waits for completion.
func runMCPIngest(t *testing.T, ctx context.Context, server *mcpServer, args ingestArgs) {
	t.Helper()
	if server == nil {
		t.Fatalf("mcp server is nil")
	}
	payload, err := callMCPTool(ctx, server.handleIngest, map[string]any{
		"graph_ref":       args.GraphRef,
		"source_dir":      args.SourceDir,
		"artifact_id":     args.ArtifactID,
		"branch":          args.Branch,
		"enrichment_mode": args.EnrichmentMode,
	})
	if err != nil {
		t.Fatalf("ingest tool: %v", err)
	}
	var response struct {
		Task taskRecord `json:"task"`
	}
	if err := json.Unmarshal(payload, &response); err != nil {
		t.Fatalf("decode ingest payload: %v", err)
	}
	if response.Task.ID == "" {
		t.Fatalf("ingest task id missing")
	}
	waitForTask(t, ctx, server.tasks, response.Task.ID)
}

// waitForTask blocks until the task completes or fails.
func waitForTask(t *testing.T, ctx context.Context, manager *taskManager, id string) {
	t.Helper()
	if manager == nil {
		t.Fatalf("task manager is nil")
	}
	ticker := time.NewTicker(250 * time.Millisecond)
	defer ticker.Stop()
	for {
		select {
		case <-ctx.Done():
			t.Fatalf("task %s timed out: %v", id, ctx.Err())
		case <-ticker.C:
			record, ok := manager.Get(id)
			if !ok {
				t.Fatalf("task %s missing", id)
			}
			switch record.Status {
			case "completed":
				return
			case "failed":
				t.Fatalf("task %s failed: %s", id, record.Error)
			}
		}
	}
}

// callMCPTool invokes an MCP tool handler and returns the JSON payload bytes.
func callMCPTool(ctx context.Context, handler func(context.Context, mcp.CallToolRequest) (*mcp.CallToolResult, error), args map[string]any) ([]byte, error) {
	if handler == nil {
		return nil, fmt.Errorf("tool handler is nil")
	}
	req := mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Arguments: args,
		},
	}
	result, err := handler(ctx, req)
	if err != nil {
		return nil, err
	}
	if result == nil || len(result.Content) == 0 {
		return nil, fmt.Errorf("empty tool result")
	}
	text := mcp.GetTextFromContent(result.Content[0])
	if strings.TrimSpace(text) == "" {
		return nil, fmt.Errorf("empty tool payload")
	}
	if result.IsError {
		return nil, fmt.Errorf("tool error: %s", text)
	}
	return []byte(text), nil
}

// loadBlockEmbeddings fetches embeddings for a single block.
func loadBlockEmbeddings(ctx context.Context, server *mcpServer, graphRef string, repoRef string, blockID string) (struct {
	ContentEmbedding []float32 `json:"content_embedding"`
}, error,
) {
	parsedRepoRef, err := parseArtifactRef(repoRef)
	if err != nil {
		return struct {
			ContentEmbedding []float32 `json:"content_embedding"`
		}{}, fmt.Errorf("parse repo ref: %w", err)
	}
	filter := repoScopeFilter(parsedRepoRef)
	query := fmt.Sprintf(`{
  block(func: eq(id, %q), first: 1) @filter(%s) {
    content_embedding
  }
}`, blockID, filter)
	var response struct {
		Block []struct {
			ContentEmbedding []float32 `json:"content_embedding"`
		} `json:"block"`
	}
	if err := callDQL(ctx, server, graphRef, repoRef, "", query, &response); err != nil {
		return struct {
			ContentEmbedding []float32 `json:"content_embedding"`
		}{}, err
	}
	if len(response.Block) == 0 {
		return struct {
			ContentEmbedding []float32 `json:"content_embedding"`
		}{}, fmt.Errorf("block %q not found", blockID)
	}
	return response.Block[0], nil
}

// loadBlockSummary fetches summary content and embeddings for a block.
func loadBlockSummary(ctx context.Context, server *mcpServer, graphRef string, repoRef string, blockID string) (struct {
	Summary          string    `json:"summary"`
	SummaryEmbedding []float32 `json:"summary_embedding"`
}, error,
) {
	parsedRepoRef, err := parseArtifactRef(repoRef)
	if err != nil {
		return struct {
			Summary          string    `json:"summary"`
			SummaryEmbedding []float32 `json:"summary_embedding"`
		}{}, fmt.Errorf("parse repo ref: %w", err)
	}
	filter := repoScopeFilter(parsedRepoRef)
	query := fmt.Sprintf(`{
  block(func: eq(id, %q), first: 1) @filter(%s) {
    summary
    summary_embedding
  }
}`, blockID, filter)
	var response struct {
		Block []struct {
			Summary          string    `json:"summary"`
			SummaryEmbedding []float32 `json:"summary_embedding"`
		} `json:"block"`
	}
	if err := callDQL(ctx, server, graphRef, repoRef, "", query, &response); err != nil {
		return struct {
			Summary          string    `json:"summary"`
			SummaryEmbedding []float32 `json:"summary_embedding"`
		}{}, err
	}
	if len(response.Block) == 0 {
		return struct {
			Summary          string    `json:"summary"`
			SummaryEmbedding []float32 `json:"summary_embedding"`
		}{}, fmt.Errorf("block %q not found", blockID)
	}
	return response.Block[0], nil
}

// loadRepoMetadata fetches artifact metadata for the given artifact_ref.
func loadRepoMetadata(ctx context.Context, server *mcpServer, graphRef string, repoRef string) (struct {
	SummaryAvailable bool   `json:"summary_available"`
	EmbeddingMode    string `json:"embedding_mode"`
	EmbeddingModel   string `json:"embedding_model"`
}, error,
) {
	parsedRepoRef, err := parseArtifactRef(repoRef)
	if err != nil {
		return struct {
			SummaryAvailable bool   `json:"summary_available"`
			EmbeddingMode    string `json:"embedding_mode"`
			EmbeddingModel   string `json:"embedding_model"`
		}{}, fmt.Errorf("parse repo ref: %w", err)
	}
	filter := joinFilterClauses("type(artifact.Metadata)", repoBranchFilter(parsedRepoRef))
	query := fmt.Sprintf(`{
  metadata(func: eq(artifact_ref, %q), first: 1) @filter(%s) {
    summary_available
    embedding_mode
    embedding_model
  }
}`, repoRefValue(parsedRepoRef), filter)
	var response struct {
		Metadata []struct {
			SummaryAvailable bool   `json:"summary_available"`
			EmbeddingMode    string `json:"embedding_mode"`
			EmbeddingModel   string `json:"embedding_model"`
		} `json:"metadata"`
	}
	if err := callDQL(ctx, server, graphRef, repoRefValue(parsedRepoRef), parsedRepoRef.Branch, query, &response); err != nil {
		return struct {
			SummaryAvailable bool   `json:"summary_available"`
			EmbeddingMode    string `json:"embedding_mode"`
			EmbeddingModel   string `json:"embedding_model"`
		}{}, err
	}
	if len(response.Metadata) == 0 {
		return struct {
			SummaryAvailable bool   `json:"summary_available"`
			EmbeddingMode    string `json:"embedding_mode"`
			EmbeddingModel   string `json:"embedding_model"`
		}{}, fmt.Errorf("artifact metadata not found for %q", repoRef)
	}
	return response.Metadata[0], nil
}

// vectorResult captures vector search result IDs.
type vectorResult struct {
	ID          string `json:"id"`
	ArtifactRef string `json:"artifact_ref"`
}

// runVectorSearch executes MCP vector search and returns block IDs.
func runVectorSearch(ctx context.Context, server *mcpServer, graphRef string, repoRef string, queryText string) ([]vectorResult, error) {
	payload, err := callMCPTool(ctx, server.handleVectorSearch, map[string]any{
		"graph_ref":    graphRef,
		"artifact_ref": repoRef,
		"node_type":    "block",
		"field":        "content",
		"query_text":   queryText,
		"limit":        5,
	})
	if err != nil {
		return nil, err
	}
	var response struct {
		Results []vectorResult `json:"results"`
	}
	if err := json.Unmarshal(payload, &response); err != nil {
		return nil, fmt.Errorf("decode vector payload: %w", err)
	}
	return response.Results, nil
}

// containsResultID reports whether the results include the target ID.
func containsResultID(results []vectorResult, target string) bool {
	for _, result := range results {
		if result.ID == target {
			return true
		}
	}
	return false
}

// containsResultIDWithPrefix reports whether the results include an ID with the target prefix.
func containsResultIDWithPrefix(results []vectorResult, prefix string) bool {
	for _, result := range results {
		if strings.HasPrefix(result.ID, prefix) {
			return true
		}
	}
	return false
}

// assertAllResultArtifactRefs verifies every vector hit stays within the requested artifact scope.
func assertAllResultArtifactRefs(t *testing.T, results []vectorResult, want string) {
	t.Helper()
	for _, result := range results {
		if strings.TrimSpace(result.ArtifactRef) != strings.TrimSpace(want) {
			t.Fatalf("unexpected artifact_ref %q in vector results; want %q; results=%+v", result.ArtifactRef, want, results)
		}
	}
}

// containsAnyToken reports whether summary contains any of the target tokens.
func containsAnyToken(summary string, tokens []string) bool {
	for _, token := range tokens {
		if token == "" {
			continue
		}
		if strings.Contains(summary, token) {
			return true
		}
	}
	return false
}

// callDQL executes the MCP DQL tool with an optional artifact_ref and decodes the response.
func callDQL(ctx context.Context, server *mcpServer, graphRef string, repoRef string, branch string, query string, target any) error {
	args := map[string]any{
		"graph_ref": graphRef,
		"query":     query,
	}
	if strings.TrimSpace(repoRef) != "" {
		args["artifact_ref"] = repoRef
	}
	if strings.TrimSpace(branch) != "" {
		args["branch"] = branch
	}
	payload, err := callMCPTool(ctx, server.handleDQLQuery, args)
	if err != nil {
		return err
	}
	var toolResponse struct {
		Response json.RawMessage `json:"response"`
	}
	if err := json.Unmarshal(payload, &toolResponse); err != nil {
		return fmt.Errorf("decode dql payload: %w", err)
	}
	if len(toolResponse.Response) == 0 {
		return fmt.Errorf("empty dql response")
	}
	if err := json.Unmarshal(toolResponse.Response, target); err != nil {
		return fmt.Errorf("decode dql response: %w", err)
	}
	return nil
}

// mustRepoRefForFixture wraps repoRefForFixture and fails the test on error.
func mustRepoRefForFixture(t *testing.T, repoDir string) core.ArtifactRef {
	t.Helper()
	ref, err := repoRefForFixture(context.Background(), repoDir)
	if err != nil {
		t.Fatalf("repo ref: %v", err)
	}
	return ref
}
