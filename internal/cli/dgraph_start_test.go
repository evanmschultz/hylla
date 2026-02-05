// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"testing"
)

// TestDgraphStartOptionsHasOverrides verifies override detection.
func TestDgraphStartOptionsHasOverrides(t *testing.T) {
	if (dgraphStartOptions{}).hasOverrides() {
		t.Fatalf("expected no overrides")
	}
	if !(dgraphStartOptions{Name: "hylla-dgraph"}).hasOverrides() {
		t.Fatalf("expected overrides when name is set")
	}
	if !(dgraphStartOptions{GRPCPort: 9090}).hasOverrides() {
		t.Fatalf("expected overrides when port is set")
	}
}

// TestRunDgraphStart_NilRunner verifies nil runner handling.
func TestRunDgraphStart_NilRunner(t *testing.T) {
	var runner *Runner
	if err := runner.runDgraphStart(context.Background(), dgraphStartOptions{}); err == nil {
		t.Fatalf("expected error for nil runner")
	}
}
