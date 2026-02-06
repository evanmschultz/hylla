// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"testing"
)

// TestEnsureDgraphReachable_EmptyAddr verifies empty addresses fail fast.
func TestEnsureDgraphReachable_EmptyAddr(t *testing.T) {
	err := ensureDgraphReachable(context.Background(), "")
	if err == nil {
		t.Fatalf("expected empty address error")
	}
}
