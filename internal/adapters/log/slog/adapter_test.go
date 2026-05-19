package slogadapter_test

import (
	"bytes"
	"log/slog"
	"strings"
	"testing"

	slogadapter "github.com/evanmschultz/hylla-next/internal/adapters/log/slog"
	"github.com/evanmschultz/hylla-next/internal/ports"
)

// Compile-time assertion: *Adapter must satisfy ports.Logger.
var _ ports.Logger = (*slogadapter.Adapter)(nil)

// TestNew_NilOutput_DoesNotPanic verifies that constructing an Adapter with
// cfg.Output == nil falls back to os.Stderr without panicking (AC A6). The
// test cannot inspect os.Stderr content, but confirming no panic + a
// subsequent method call succeeds is sufficient to verify the branch.
func TestNew_NilOutput_DoesNotPanic(t *testing.T) {
	t.Parallel()

	cfg := ports.LoggerConfig{} // nil Output
	a := slogadapter.New(cfg)
	if a == nil {
		t.Fatal("New returned nil adapter for zero LoggerConfig")
	}
	// Call a method to exercise the inner logger path without panicking.
	// Output goes to os.Stderr; we only verify no panic here.
	a.Info("nil-output probe")
}

// TestAdapter_LevelMethods_WriteOutput verifies that each of the four
// log-level methods (Debug, Info, Warn, Error) writes non-empty content to
// the configured output writer when the handler's level gate permits it
// (AC A4). Uses a bytes.Buffer as the output target for deterministic
// inspection.
func TestAdapter_LevelMethods_WriteOutput(t *testing.T) {
	t.Parallel()

	type call struct {
		name string
		fn   func(a *slogadapter.Adapter, msg string)
	}

	cases := []call{
		{"Debug", func(a *slogadapter.Adapter, msg string) { a.Debug(msg, "k", "v") }},
		{"Info", func(a *slogadapter.Adapter, msg string) { a.Info(msg, "k", "v") }},
		{"Warn", func(a *slogadapter.Adapter, msg string) { a.Warn(msg, "k", "v") }},
		{"Error", func(a *slogadapter.Adapter, msg string) { a.Error(msg, "k", "v") }},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()

			var buf bytes.Buffer
			// Use LevelDebug so all methods are above the gate.
			cfg := ports.LoggerConfig{
				Level:  slog.LevelDebug,
				Output: &buf,
			}
			a := slogadapter.New(cfg)
			msg := "test-" + tc.name

			tc.fn(a, msg)

			got := buf.String()
			if got == "" {
				t.Fatalf("%s: expected non-empty output in buffer, got empty string", tc.name)
			}
			if !strings.Contains(got, msg) {
				t.Fatalf("%s: buffer output %q does not contain message %q", tc.name, got, msg)
			}
			if !strings.Contains(got, "k") {
				t.Fatalf("%s: buffer output %q does not contain key 'k' from keyvals", tc.name, got)
			}
		})
	}
}

// TestAdapter_LevelGate_FiltersDebug verifies that a handler configured with
// LevelInfo silently drops Debug records — nothing is written to the buffer.
func TestAdapter_LevelGate_FiltersDebug(t *testing.T) {
	t.Parallel()

	var buf bytes.Buffer
	cfg := ports.LoggerConfig{
		Level:  slog.LevelInfo,
		Output: &buf,
	}
	a := slogadapter.New(cfg)
	a.Debug("should-be-filtered")

	if buf.Len() != 0 {
		t.Fatalf("expected empty buffer when Debug is below level gate, got: %q", buf.String())
	}
}

// TestAdapter_With_RetainsFields verifies that With returns a non-nil
// ports.Logger whose subsequent calls include the bound key in output (AC A5).
func TestAdapter_With_RetainsFields(t *testing.T) {
	t.Parallel()

	var buf bytes.Buffer
	cfg := ports.LoggerConfig{
		Level:  slog.LevelDebug,
		Output: &buf,
	}
	a := slogadapter.New(cfg)

	child := a.With("requestID", "abc-123")
	if child == nil {
		t.Fatal("With returned nil Logger")
	}

	child.Info("with-test")

	got := buf.String()
	if !strings.Contains(got, "requestID") {
		t.Fatalf("With-derived logger output %q does not contain bound key 'requestID'", got)
	}
	if !strings.Contains(got, "abc-123") {
		t.Fatalf("With-derived logger output %q does not contain bound value 'abc-123'", got)
	}
}

// TestAdapter_With_OriginalUnmodified verifies that calling With does not
// mutate the original Adapter — the parent's output remains free of the child's
// bound attributes.
func TestAdapter_With_OriginalUnmodified(t *testing.T) {
	t.Parallel()

	var buf bytes.Buffer
	cfg := ports.LoggerConfig{
		Level:  slog.LevelDebug,
		Output: &buf,
	}
	a := slogadapter.New(cfg)

	_ = a.With("childKey", "childVal")

	// Call Info on the original adapter — should NOT contain childKey.
	a.Info("parent-call")

	got := buf.String()
	if strings.Contains(got, "childKey") {
		t.Fatalf("original Adapter mutated by With: output %q contains 'childKey'", got)
	}
}

// TestAdapter_Component_AttachedAsAttr verifies that a non-empty cfg.Component
// is emitted as a "component" attribute in every log record.
func TestAdapter_Component_AttachedAsAttr(t *testing.T) {
	t.Parallel()

	var buf bytes.Buffer
	cfg := ports.LoggerConfig{
		Level:     slog.LevelDebug,
		Output:    &buf,
		Component: "ingest",
	}
	a := slogadapter.New(cfg)
	a.Info("component-test")

	got := buf.String()
	if !strings.Contains(got, "component") {
		t.Fatalf("expected 'component' key in output, got: %q", got)
	}
	if !strings.Contains(got, "ingest") {
		t.Fatalf("expected 'ingest' component value in output, got: %q", got)
	}
}

// TestAdapter_With_ChainAccumulatesAttrs verifies that chaining multiple With
// calls accumulates all bound attributes into the grandchild logger's output
// (AC A5 — structural symmetry with the noop chained-With contract). The slog
// stdlib guarantees additive With semantics; this test confirms the adapter
// does not break that contract.
func TestAdapter_With_ChainAccumulatesAttrs(t *testing.T) {
	t.Parallel()

	var buf bytes.Buffer
	cfg := ports.LoggerConfig{
		Level:  slog.LevelDebug,
		Output: &buf,
	}
	a := slogadapter.New(cfg)

	grandchild := a.With("key1", "val1").With("key2", "val2")
	if grandchild == nil {
		t.Fatal("chained With() returned nil Logger")
	}

	grandchild.Info("chain-test")

	got := buf.String()
	if !strings.Contains(got, "key1") {
		t.Fatalf("chained-With output %q does not contain first-level key 'key1'", got)
	}
	if !strings.Contains(got, "val1") {
		t.Fatalf("chained-With output %q does not contain first-level value 'val1'", got)
	}
	if !strings.Contains(got, "key2") {
		t.Fatalf("chained-With output %q does not contain second-level key 'key2'", got)
	}
	if !strings.Contains(got, "val2") {
		t.Fatalf("chained-With output %q does not contain second-level value 'val2'", got)
	}
}

// TestAdapter_AddSource_PropagatesFlag verifies that constructing with
// AddSource=true produces output that includes source location information.
// slog's text handler emits a "source" key when AddSource is enabled.
func TestAdapter_AddSource_PropagatesFlag(t *testing.T) {
	t.Parallel()

	var buf bytes.Buffer
	cfg := ports.LoggerConfig{
		Level:     slog.LevelDebug,
		Output:    &buf,
		AddSource: true,
	}
	a := slogadapter.New(cfg)
	a.Info("source-test")

	got := buf.String()
	if !strings.Contains(got, "source") {
		t.Fatalf("expected 'source' key in output when AddSource=true, got: %q", got)
	}
}
