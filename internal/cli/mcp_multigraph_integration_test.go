// Package cli provides MCP integration tests for multi-graph behavior.
package cli

import (
	"context"
	"encoding/json"
	"fmt"
	"os/exec"
	"path/filepath"
	"testing"
	"time"

	dgraphstore "github.com/evanmschultz/hylla/internal/adapters/storage/dgraph"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/testutil"
	"github.com/mark3labs/mcp-go/mcp"
)

const dgraphImageMulti = "dgraph/standalone:v25.1.0"

// blockDepsResponse captures the DQL response for block dependency queries.
type blockDepsResponse struct {
	Blocks []blockDepsEntry `json:"blocks"`
}

// blockDepsEntry captures a block with third-party dependency metadata.
type blockDepsEntry struct {
	ID             string   `json:"id"`
	RepoRef        string   `json:"repo_ref"`
	DepsThirdParty []string `json:"deps_third_party"`
}

// packageLookupResponse captures a package lookup response.
type packageLookupResponse struct {
	Pkg []struct {
		ID string `json:"id"`
	} `json:"pkg"`
}

// dqlToolResponse wraps the MCP DQL tool payload.
type dqlToolResponse struct {
	GraphRef string          `json:"graph_ref"`
	Response json.RawMessage `json:"response"`
}

// TestMCP_MultiGraphCrossRepoLookup verifies cross-graph package IDs resolve between graphs.
func TestMCP_MultiGraphCrossRepoLookup(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping multi-graph integration test in short mode")
	}
	if _, err := exec.LookPath("gopls"); err != nil {
		t.Skipf("gopls not installed: %v", err)
	}
	t.Setenv(testutil.DgraphReuseEnv, "false")

	ctx, cancel := context.WithTimeout(context.Background(), 4*time.Minute)
	defer cancel()
	_, addrA := testutil.StartDgraphContainer(t, dgraphImageMulti)
	_, addrB := testutil.StartDgraphContainer(t, dgraphImageMulti)
	if addrA == addrB {
		t.Fatalf("expected distinct dgraph instances, got %q", addrA)
	}

	schemaPath := filepath.Join("..", "..", "resources", "schema", "dgraph_v25.dql")
	schema, err := dgraphstore.LoadSchemaFile(schemaPath)
	if err != nil {
		t.Fatalf("load schema: %v", err)
	}

	config := core.DefaultConfig()
	config.Ingest.EnrichmentMode = core.EnrichmentModeStructuralOnly
	config.MCP.DefaultGraph = "graph-a"
	strict := true
	config.MCP.StrictGraphRef = &strict
	disable := false
	config.MCP.DiscoverRepoGraph = &disable
	config.MCP.DiscoverLocalGraphs = &disable
	config.Graphs = core.GraphRegistry{
		"graph-a": {Backend: "dgraph", Addr: addrA},
		"graph-b": {Backend: "dgraph", Addr: addrB},
	}

	server, err := newMCPServer(&stubLogger{}, nil, config, schema, GlobalOptions{})
	if err != nil {
		t.Fatalf("new MCP server: %v", err)
	}
	t.Cleanup(func() {
		if err := server.close(); err != nil {
			t.Logf("close mcp server resources: %v", err)
		}
	})

	repoA := testutil.FixtureRepoPath(t, "hylla-fixture-go")
	repoB := testutil.FixtureRepoPath(t, "hylla-fixture-go-2")

	repoARef, err := repoRefForFixture(ctx, repoA)
	if err != nil {
		t.Fatalf("repoA ref: %v", err)
	}
	repoBRef, err := repoRefForFixture(ctx, repoB)
	if err != nil {
		t.Fatalf("repoB ref: %v", err)
	}

	if err := ingestFixtureRepo(ctx, server, "graph-a", repoA, repoARef); err != nil {
		t.Fatalf("ingest graph-a: %v", err)
	}
	if err := ingestFixtureRepo(ctx, server, "graph-b", repoB, repoBRef); err != nil {
		t.Fatalf("ingest graph-b: %v", err)
	}
	depID := fmt.Sprintf("%s/pkg/ping", repoBRef.RepoID)

	queryA := `{
  blocks(func: has(block_kind), first: 50) {
    id
    repo_ref
    deps_third_party
  }
}`
	payloadA, err := runDQLQueryPayload(ctx, server, "graph-a", queryA)
	if err != nil {
		t.Fatalf("graph-a query: %v", err)
	}
	responseA := blockDepsResponse{}
	if err := json.Unmarshal(payloadA.Response, &responseA); err != nil {
		t.Fatalf("decode graph-a response: %v", err)
	}
	if len(responseA.Blocks) == 0 {
		t.Fatalf("expected blocks with third-party deps in graph-a results; raw=%s", string(payloadA.Response))
	}
	block, ok := findBlockWithThirdPartyDep(responseA.Blocks, depID)
	if !ok {
		t.Fatalf("expected dependency %q in graph-a results", depID)
	}
	if block.RepoRef == "" {
		t.Fatalf("expected repo_ref on block %q", block.ID)
	}

	queryB := fmt.Sprintf(`{
  pkg(func: eq(id, %q), first: 1) @filter(eq(repo_ref, %q)) {
    id
  }
}`, depID, repoBRef.String())
	responseB := packageLookupResponse{}
	if err := runDQLQuery(ctx, server, "graph-b", queryB, &responseB); err != nil {
		t.Fatalf("graph-b query: %v", err)
	}
	if len(responseB.Pkg) != 1 || responseB.Pkg[0].ID != depID {
		t.Fatalf("expected graph-b to return %q, got %+v", depID, responseB.Pkg)
	}
}

// ingestFixtureRepo runs a structural-only ingest for the named graph using the repo ref.
func ingestFixtureRepo(ctx context.Context, server *mcpServer, graphRef string, repoDir string, repoRef core.RepoRef) error {
	if server == nil {
		return fmt.Errorf("mcp server is nil")
	}
	graph, err := server.registry.selectGraph(graphRef)
	if err != nil {
		return err
	}
	state := &taskState{manager: newTaskManager(server.logger), id: graphRef}
	return server.runIngest(ctx, state, graph, ingestArgs{
		RepoDir:        repoDir,
		RepoID:         repoRef.RepoID,
		Branch:         repoRef.Branch,
		EnrichmentMode: core.EnrichmentModeStructuralOnly,
		GraphRef:       graphRef,
	})
}

// repoRefForFixture builds a repo ref from module path + git branch, falling back to the repo dir name.
func repoRefForFixture(ctx context.Context, repoDir string) (core.RepoRef, error) {
	repoID, err := modulePathFromGoMod(repoDir)
	if err != nil || repoID == "" {
		repoID = filepath.Base(repoDir)
	}
	branch, _, err := gitMetadata(ctx, repoDir)
	if err != nil || branch == "" {
		branch = "main"
	}
	return core.RepoRef{RepoID: repoID, Branch: branch}, nil
}

// runDQLQuery executes an MCP DQL query against the selected graph.
func runDQLQuery(ctx context.Context, server *mcpServer, graphRef string, query string, target any) error {
	payload, err := runDQLQueryPayload(ctx, server, graphRef, query)
	if err != nil {
		return err
	}
	if len(payload.Response) == 0 {
		return fmt.Errorf("empty dql response")
	}
	if err := json.Unmarshal(payload.Response, target); err != nil {
		return fmt.Errorf("decode dql response: %w", err)
	}
	return nil
}

// runDQLQueryPayload runs the DQL tool and returns the decoded tool payload.
func runDQLQueryPayload(ctx context.Context, server *mcpServer, graphRef string, query string) (dqlToolResponse, error) {
	req := mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Arguments: map[string]any{
				"query":     query,
				"graph_ref": graphRef,
			},
		},
	}
	result, err := server.handleDQLQuery(ctx, req)
	if err != nil {
		return dqlToolResponse{}, err
	}
	if result == nil || len(result.Content) == 0 {
		return dqlToolResponse{}, fmt.Errorf("empty tool result")
	}
	var raw string
	switch content := result.Content[0].(type) {
	case mcp.TextContent:
		raw = content.Text
	case *mcp.TextContent:
		raw = content.Text
	default:
		return dqlToolResponse{}, fmt.Errorf("unexpected content type %T", result.Content[0])
	}
	var payload dqlToolResponse
	if err := json.Unmarshal([]byte(raw), &payload); err != nil {
		return dqlToolResponse{}, fmt.Errorf("decode tool payload: %w", err)
	}
	return payload, nil
}

// findBlockWithThirdPartyDep locates a block that includes the target dep.
func findBlockWithThirdPartyDep(blocks []blockDepsEntry, target string) (blockDepsEntry, bool) {
	for _, block := range blocks {
		for _, dep := range block.DepsThirdParty {
			if dep == target {
				return block, true
			}
		}
	}
	return blockDepsEntry{}, false
}
