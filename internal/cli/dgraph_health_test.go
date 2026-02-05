// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"errors"
	"testing"
)

// TestEnsureDgraphReachable_Empty verifies empty address errors.
func TestEnsureDgraphReachable_Empty(t *testing.T) {
	if err := ensureDgraphReachable(context.TODO(), ""); err == nil {
		t.Fatalf("expected error for empty address")
	}
}

// TestDgraphReachabilityError verifies the user-facing error format.
func TestDgraphReachabilityError(t *testing.T) {
	err := dgraphReachabilityError("localhost:9999")
	if err == nil {
		t.Fatalf("expected error")
	}
	var unavailable *dgraphUnavailableError
	if !errors.As(err, &unavailable) {
		t.Fatalf("expected dgraphUnavailableError type")
	}
	if unavailable.addr != "localhost:9999" {
		t.Fatalf("addr = %q, want %q", unavailable.addr, "localhost:9999")
	}
	if unavailable.Error() == "" {
		t.Fatalf("expected error message")
	}
}
