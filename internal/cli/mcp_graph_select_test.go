// Package cli wires CLI commands to application services.
package cli

import (
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestResolveMCPConfigSelection_Filtered verifies graph filtering behavior.
func TestResolveMCPConfigSelection_Filtered(t *testing.T) {
	t.Parallel()
	config := core.DefaultConfig()
	config.Graphs = core.GraphRegistry{
		"graph-a": {Backend: "dgraph", Addr: "localhost:9191"},
		"graph-b": {Backend: "hylla", BaseURL: "https://api"},
	}
	resolved, refs, err := resolveMCPConfigSelection(config, mcpOptions{
		DefaultGraph: "graph-a",
		GraphRefs:    []string{"graph-a"},
	})
	if err != nil {
		t.Fatalf("resolveMCPConfigSelection: %v", err)
	}
	if len(refs) != 1 || refs[0] != "graph-a" {
		t.Fatalf("unexpected refs: %v", refs)
	}
	if len(resolved.Graphs) != 1 {
		t.Fatalf("expected filtered graphs, got %d", len(resolved.Graphs))
	}
}

// TestNormalizeGraphRefs verifies de-duplication and trimming.
func TestNormalizeGraphRefs(t *testing.T) {
	t.Parallel()
	refs := normalizeGraphRefs([]string{"graph-a", " graph-a ", "", "graph-b"})
	if len(refs) != 2 {
		t.Fatalf("expected 2 refs, got %d", len(refs))
	}
}

// TestDgraphTargetsForMCP verifies target selection skips non-dgraph graphs.
func TestDgraphTargetsForMCP(t *testing.T) {
	t.Parallel()
	config := core.DefaultConfig()
	config.Graphs = core.GraphRegistry{
		"graph-a": {Backend: "dgraph", Addr: "localhost:9191"},
		"graph-b": {Backend: "hylla", BaseURL: "https://api"},
	}
	targets, err := dgraphTargetsForMCP(config, []string{"graph-a", "graph-b"})
	if err != nil {
		t.Fatalf("dgraphTargetsForMCP: %v", err)
	}
	if len(targets) != 1 || targets[0].Name != "graph-a" {
		t.Fatalf("unexpected targets: %#v", targets)
	}
}

// TestDgraphTargetsForMCP_All verifies fallback to all graphs when refs are empty.
func TestDgraphTargetsForMCP_All(t *testing.T) {
	t.Parallel()
	config := core.Config{Dgraph: core.DgraphConfig{Addr: "localhost:9080"}}
	targets, err := dgraphTargetsForMCP(config, nil)
	if err != nil {
		t.Fatalf("dgraphTargetsForMCP: %v", err)
	}
	if len(targets) != 1 || targets[0].Name != "local" {
		t.Fatalf("unexpected targets: %#v", targets)
	}
}

// TestResolveMCPConfigSelection_DefaultFallback verifies default graph fallback.
func TestResolveMCPConfigSelection_DefaultFallback(t *testing.T) {
	t.Parallel()
	config := core.DefaultConfig()
	config.Graphs = core.GraphRegistry{
		"graph-a": {Backend: "dgraph", Addr: "localhost:9191"},
	}
	resolved, refs, err := resolveMCPConfigSelection(config, mcpOptions{
		DefaultGraph: "missing",
		GraphRefs:    []string{"graph-a"},
	})
	if err != nil {
		t.Fatalf("resolveMCPConfigSelection: %v", err)
	}
	if resolved.MCP.DefaultGraph != "graph-a" {
		t.Fatalf("default graph = %q, want graph-a", resolved.MCP.DefaultGraph)
	}
	if len(refs) != 1 || refs[0] != "graph-a" {
		t.Fatalf("unexpected refs: %v", refs)
	}
}

// TestFilterGraphRegistry_LocalMissingAddr verifies missing local addr errors.
func TestFilterGraphRegistry_LocalMissingAddr(t *testing.T) {
	t.Parallel()
	config := core.Config{}
	if _, err := filterGraphRegistry(config, []string{"local"}); err == nil {
		t.Fatalf("expected error for missing local addr")
	}
}

// TestFilterGraphRegistry_MissingGraph verifies missing graph errors.
func TestFilterGraphRegistry_MissingGraph(t *testing.T) {
	t.Parallel()
	config := core.Config{}
	if _, err := filterGraphRegistry(config, []string{"graph-a"}); err == nil {
		t.Fatalf("expected error for missing graph")
	}
}

// TestFilterGraphRegistry_UnknownGraph verifies unknown graph errors.
func TestFilterGraphRegistry_UnknownGraph(t *testing.T) {
	t.Parallel()
	config := core.Config{
		Graphs: core.GraphRegistry{
			"graph-a": {Backend: "dgraph", Addr: "localhost:9191"},
		},
	}
	if _, err := filterGraphRegistry(config, []string{"graph-b"}); err == nil {
		t.Fatalf("expected error for unknown graph")
	}
}

// TestDgraphTargetsForMCP_MissingAddr verifies address resolution errors.
func TestDgraphTargetsForMCP_MissingAddr(t *testing.T) {
	t.Parallel()
	config := core.Config{
		Graphs: core.GraphRegistry{
			"graph-a": {Backend: "dgraph"},
		},
	}
	if _, err := dgraphTargetsForMCP(config, []string{"graph-a"}); err == nil {
		t.Fatalf("expected error for missing addr")
	}
}

// TestDgraphTargetsForMCP_LocalMissingAddr verifies local addr errors.
func TestDgraphTargetsForMCP_LocalMissingAddr(t *testing.T) {
	t.Parallel()
	config := core.Config{}
	if _, err := dgraphTargetsForMCP(config, []string{"local"}); err == nil {
		t.Fatalf("expected error for missing local addr")
	}
}
