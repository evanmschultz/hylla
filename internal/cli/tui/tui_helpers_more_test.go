// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import "testing"

// TestDgraphUnavailableError verifies error formatting helpers.
func TestDgraphUnavailableError(t *testing.T) {
	err := NewDgraphUnavailableError("localhost:9080")
	if err == nil {
		t.Fatalf("expected error instance")
	}
	if err.Error() == "" {
		t.Fatalf("expected error message")
	}
}

// TestModelInList verifies model list lookups.
func TestModelInList(t *testing.T) {
	if modelInList([]string{"gpt-4o-mini"}, "gpt-4o-mini") == false {
		t.Fatalf("expected model to be found")
	}
	if modelInList([]string{"gpt-4o-mini"}, "missing") {
		t.Fatalf("expected model to be missing")
	}
}

// TestParsePort verifies port parsing helpers.
func TestParsePort(t *testing.T) {
	if parsePort("8080") != 8080 {
		t.Fatalf("expected parsed port")
	}
	if parsePort("bad") != 0 {
		t.Fatalf("expected zero for invalid port")
	}
}

// TestPopScreenCmd verifies pop screen command payloads.
func TestPopScreenCmd(t *testing.T) {
	cmd := popScreenCmd()
	if cmd == nil {
		t.Fatalf("expected pop cmd")
	}
	msg := cmd()
	if _, ok := msg.(popScreenMsg); !ok {
		t.Fatalf("expected pop screen msg")
	}
}
