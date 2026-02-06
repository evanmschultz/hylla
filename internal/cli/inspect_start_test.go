// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"testing"
)

// TestStartInspectDgraph_InvalidPort verifies invalid port overrides fail fast.
func TestStartInspectDgraph_InvalidPort(t *testing.T) {
	_, err := startInspectDgraph(
		context.Background(),
		inspectDgraphTarget{GraphRef: "local", Addr: "localhost:9080"},
		dgraphStartOptions{GRPCPort: -1},
	)
	if err == nil {
		t.Fatalf("expected invalid port error")
	}
}
