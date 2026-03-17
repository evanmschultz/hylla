// Package cli wires CLI commands to application services.
package cli

import (
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestDefaultMenuDefaults_BuildsDefaults verifies interactive defaults are populated.
func TestDefaultMenuDefaults_BuildsDefaults(t *testing.T) {
	config := core.Config{
		Dgraph: core.DgraphConfig{Addr: "localhost:9080"},
		MCP:    core.MCPConfig{DefaultGraph: "local"},
	}
	defaults, err := defaultMenuDefaults(config)
	if err != nil {
		t.Fatalf("defaultMenuDefaults: %v", err)
	}
	if defaults.SourceDir == "" {
		t.Fatalf("expected repo dir default")
	}
	if defaults.DefaultGraph != "local" {
		t.Fatalf("default graph = %q, want %q", defaults.DefaultGraph, "local")
	}
	if len(defaults.DgraphGraphs) == 0 {
		t.Fatalf("expected dgraph graph defaults")
	}
	if len(defaults.MCPGraphs) == 0 {
		t.Fatalf("expected MCP graph defaults")
	}
}
