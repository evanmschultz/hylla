// Package cli wires CLI commands to application services.
package cli

import (
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestResolveDefaultDgraphAddr verifies default address selection.
func TestResolveDefaultDgraphAddr(t *testing.T) {
	config := core.DefaultConfig()
	addr, err := resolveDefaultDgraphAddr(config)
	if err != nil {
		t.Fatalf("resolveDefaultDgraphAddr: %v", err)
	}
	if addr != config.Dgraph.Addr {
		t.Fatalf("addr = %q, want %q", addr, config.Dgraph.Addr)
	}
	config.Graphs = core.GraphRegistry{
		"graph-a": {Backend: "dgraph", Addr: "localhost:9191"},
	}
	config.MCP.DefaultGraph = "graph-a"
	addr, err = resolveDefaultDgraphAddr(config)
	if err != nil {
		t.Fatalf("resolveDefaultDgraphAddr: %v", err)
	}
	if addr != "localhost:9191" {
		t.Fatalf("addr = %q, want %q", addr, "localhost:9191")
	}
}

// TestResolveDefaultDgraphAddr_NonDgraph verifies non-dgraph defaults return empty addr.
func TestResolveDefaultDgraphAddr_NonDgraph(t *testing.T) {
	config := core.DefaultConfig()
	config.Graphs = core.GraphRegistry{
		"remote": {Backend: "hylla", BaseURL: "https://example.com"},
	}
	config.MCP.DefaultGraph = "remote"
	addr, err := resolveDefaultDgraphAddr(config)
	if err != nil {
		t.Fatalf("resolveDefaultDgraphAddr: %v", err)
	}
	if addr != "" {
		t.Fatalf("expected empty addr, got %q", addr)
	}
}

// TestResolveDefaultDgraphAddr_MissingGraph verifies missing graph errors.
func TestResolveDefaultDgraphAddr_MissingGraph(t *testing.T) {
	config := core.DefaultConfig()
	config.MCP.DefaultGraph = "missing"
	if _, err := resolveDefaultDgraphAddr(config); err == nil {
		t.Fatalf("expected error for missing graph")
	}
}

// TestResolveDefaultDgraphAddr_MissingAddr verifies missing addr errors.
func TestResolveDefaultDgraphAddr_MissingAddr(t *testing.T) {
	config := core.DefaultConfig()
	config.Dgraph.Addr = ""
	config.Graphs = core.GraphRegistry{
		"graph-a": {Backend: "dgraph"},
	}
	config.MCP.DefaultGraph = "graph-a"
	if _, err := resolveDefaultDgraphAddr(config); err == nil {
		t.Fatalf("expected error for missing addr")
	}
}
