package ports_test

import (
	"testing"

	"github.com/evanmschultz/hylla-next/internal/ports"
)

// Compile-time interface-satisfaction assertion. This declaration causes a
// compile error immediately if FakeLogger drifts from the Logger interface —
// no test run needed to catch the mismatch.
var _ ports.Logger = (*ports.FakeLogger)(nil)

// TestFakeLogger_RecordsCall verifies that each log-level method (Debug, Info,
// Warn, Error) appends a FakeLogCall with the correct Level string, message,
// and keyvals to the Calls slice.
func TestFakeLogger_RecordsCall(t *testing.T) {
	type logFn func(f *ports.FakeLogger, msg string, keyvals ...any)

	cases := []struct {
		name      string
		callFn    logFn
		wantLevel string
	}{
		{
			name:      "Debug",
			callFn:    func(f *ports.FakeLogger, msg string, kv ...any) { f.Debug(msg, kv...) },
			wantLevel: "DEBUG",
		},
		{
			name:      "Info",
			callFn:    func(f *ports.FakeLogger, msg string, kv ...any) { f.Info(msg, kv...) },
			wantLevel: "INFO",
		},
		{
			name:      "Warn",
			callFn:    func(f *ports.FakeLogger, msg string, kv ...any) { f.Warn(msg, kv...) },
			wantLevel: "WARN",
		},
		{
			name:      "Error",
			callFn:    func(f *ports.FakeLogger, msg string, kv ...any) { f.Error(msg, kv...) },
			wantLevel: "ERROR",
		},
	}

	for _, tc := range cases {
		t.Run(tc.name+"_RecordsLevelAndMessage", func(t *testing.T) {
			f := &ports.FakeLogger{}
			tc.callFn(f, "test message", "key", "value")

			if len(f.Calls) != 1 {
				t.Fatalf("got %d calls, want 1", len(f.Calls))
			}
			got := f.Calls[0]
			if got.Level != tc.wantLevel {
				t.Errorf("Level = %q, want %q", got.Level, tc.wantLevel)
			}
			if got.Msg != "test message" {
				t.Errorf("Msg = %q, want %q", got.Msg, "test message")
			}
			if len(got.Keyvals) != 2 || got.Keyvals[0] != "key" || got.Keyvals[1] != "value" {
				t.Errorf("Keyvals = %v, want [key value]", got.Keyvals)
			}
		})

		t.Run(tc.name+"_NoKeyvals_NilKeyvals", func(t *testing.T) {
			f := &ports.FakeLogger{}
			tc.callFn(f, "no keys")

			if len(f.Calls) != 1 {
				t.Fatalf("got %d calls, want 1", len(f.Calls))
			}
			// No keyvals passed — Keyvals slice has length 0 (may be nil).
			if len(f.Calls[0].Keyvals) != 0 {
				t.Errorf("Keyvals = %v, want nil/empty", f.Calls[0].Keyvals)
			}
		})
	}
}

// TestFakeLogger_With_ReturnsFunctionalLogger verifies that a logger returned
// by With is non-nil, satisfies the Logger interface, and records calls on the
// returned logger (not on the parent). This covers AC A5.
func TestFakeLogger_With_ReturnsFunctionalLogger(t *testing.T) {
	parent := &ports.FakeLogger{}
	child := parent.With("component", "ingest")

	if child == nil {
		t.Fatal("With returned nil Logger")
	}

	// Calling Info on the child must succeed without panic.
	child.Info("from child", "x", 1)

	// The child should have recorded the call — verify by type-asserting.
	childFake, ok := child.(*ports.FakeLogger)
	if !ok {
		t.Fatal("With did not return *FakeLogger")
	}
	if len(childFake.Calls) != 1 {
		t.Fatalf("child.Calls: got %d, want 1", len(childFake.Calls))
	}
	if childFake.Calls[0].Level != "INFO" || childFake.Calls[0].Msg != "from child" {
		t.Errorf("child.Calls[0] = %+v, want {Level:INFO Msg:from child}", childFake.Calls[0])
	}
}

// TestFakeLogger_With_IsolatesChildCalls is the canonical AC A8 verification.
// After child := parent.With("k","v"); child.Info("msg"):
//   - len(parent.Calls) == 0 (parent's Calls is NOT mutated)
//   - len(child.(*FakeLogger).Calls) == 1 (child records its own call)
func TestFakeLogger_With_IsolatesChildCalls(t *testing.T) {
	parent := &ports.FakeLogger{}
	child := parent.With("k", "v")

	child.Info("msg")

	// Parent Calls must be empty (Impl A isolation).
	if len(parent.Calls) != 0 {
		t.Errorf("parent.Calls: got %d, want 0 (Impl A: parent must not be mutated by child call)", len(parent.Calls))
	}

	childFake, ok := child.(*ports.FakeLogger)
	if !ok {
		t.Fatal("child is not *ports.FakeLogger")
	}
	if len(childFake.Calls) != 1 {
		t.Errorf("child.Calls: got %d, want 1", len(childFake.Calls))
	}
}

// TestFakeLogger_With_AccumulatesAttrs verifies that chained With calls merge
// attrs in order: grandparent → parent → child. This verifies the WithAttrs
// chain semantics across multiple levels.
func TestFakeLogger_With_AccumulatesAttrs(t *testing.T) {
	grandparent := &ports.FakeLogger{}
	parent := grandparent.With("level", "one").(*ports.FakeLogger)
	child := parent.With("level", "two").(*ports.FakeLogger)

	// parent.WithAttrs should have the grandparent's attrs.
	if len(parent.WithAttrs) != 2 {
		t.Errorf("parent.WithAttrs len: got %d, want 2 (%v)", len(parent.WithAttrs), parent.WithAttrs)
	}

	// child.WithAttrs should have both parent and grandparent attrs (4 elements).
	if len(child.WithAttrs) != 4 {
		t.Errorf("child.WithAttrs len: got %d, want 4 (%v)", len(child.WithAttrs), child.WithAttrs)
	}
}

// TestFakeLogger_ZeroValue_AllMethodsSucceed verifies that a zero-value
// FakeLogger can be used without any setup and does not panic. This matches the
// zero-value behavior documented in FakeLogger's Godoc.
func TestFakeLogger_ZeroValue_AllMethodsSucceed(t *testing.T) {
	f := &ports.FakeLogger{}

	// None of these should panic.
	f.Debug("debug msg")
	f.Info("info msg")
	f.Warn("warn msg")
	f.Error("error msg")
	child := f.With("k", "v")
	child.Info("child msg")

	if len(f.Calls) != 4 {
		t.Errorf("parent.Calls: got %d, want 4", len(f.Calls))
	}
}
