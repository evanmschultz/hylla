package noop_test

import (
	"testing"

	"github.com/evanmschultz/hylla-next/internal/adapters/log/noop"
	"github.com/evanmschultz/hylla-next/internal/ports"
)

// Compile-time assertion: *noop.Adapter must satisfy ports.Logger.
var _ ports.Logger = (*noop.Adapter)(nil)

// TestNew_ReturnsNonNil verifies that New() returns a non-nil adapter.
func TestNew_ReturnsNonNil(t *testing.T) {
	t.Parallel()
	a := noop.New()
	if a == nil {
		t.Fatal("New() returned nil; want non-nil *Adapter")
	}
}

// TestAdapter_AllMethods_DoNotPanic verifies that every Logger method on a
// New() adapter completes without panicking. The NoOp adapter discards all
// output — the only observable guarantee is no panic.
func TestAdapter_AllMethods_DoNotPanic(t *testing.T) {
	t.Parallel()

	type logCall func(a *noop.Adapter)

	tests := []struct {
		name string
		call logCall
	}{
		{
			name: "Debug with no keyvals",
			call: func(a *noop.Adapter) { a.Debug("debug message") },
		},
		{
			name: "Debug with keyvals",
			call: func(a *noop.Adapter) { a.Debug("debug message", "k", "v") },
		},
		{
			name: "Info with no keyvals",
			call: func(a *noop.Adapter) { a.Info("info message") },
		},
		{
			name: "Info with keyvals",
			call: func(a *noop.Adapter) { a.Info("info message", "k", "v") },
		},
		{
			name: "Warn with no keyvals",
			call: func(a *noop.Adapter) { a.Warn("warn message") },
		},
		{
			name: "Warn with keyvals",
			call: func(a *noop.Adapter) { a.Warn("warn message", "k", "v") },
		},
		{
			name: "Error with no keyvals",
			call: func(a *noop.Adapter) { a.Error("error message") },
		},
		{
			name: "Error with keyvals",
			call: func(a *noop.Adapter) { a.Error("error message", "k", "v") },
		},
	}

	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			a := noop.New()
			tc.call(a) // must not panic
		})
	}
}

// TestAdapter_With_ReturnsNonNilLogger verifies that With returns a non-nil
// Logger that also satisfies the ports.Logger interface and does not panic
// on subsequent calls.
func TestAdapter_With_ReturnsNonNilLogger(t *testing.T) {
	t.Parallel()

	a := noop.New()
	got := a.With("key", "value")

	if got == nil {
		t.Fatal("With() returned nil; want non-nil ports.Logger")
	}

	// The returned Logger must itself be callable without panic.
	got.Debug("post-with debug")
	got.Info("post-with info")
	got.Warn("post-with warn")
	got.Error("post-with error")
}

// TestAdapter_With_ChainDoesNotPanic verifies that chaining multiple With
// calls (the full With-chaining contract from ports.Logger) does not panic.
func TestAdapter_With_ChainDoesNotPanic(t *testing.T) {
	t.Parallel()

	a := noop.New()
	chained := a.With("k1", "v1").With("k2", "v2").With("k3", "v3")

	if chained == nil {
		t.Fatal("chained With() returned nil; want non-nil ports.Logger")
	}

	chained.Info("message after chain")
}

// TestAdapter_With_NoKeyvals verifies that With called with no arguments
// returns a usable Logger (zero-length keyvals is valid per the interface
// contract).
func TestAdapter_With_NoKeyvals(t *testing.T) {
	t.Parallel()

	a := noop.New()
	got := a.With()

	if got == nil {
		t.Fatal("With() with no args returned nil; want non-nil ports.Logger")
	}
}
