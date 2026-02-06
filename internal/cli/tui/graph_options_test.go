// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import "testing"

// TestDedupeGraphOptions verifies duplicates are removed.
func TestDedupeGraphOptions(t *testing.T) {
	input := []GraphOption{
		{Name: "local", Label: "local (dgraph localhost:9080)"},
		{Name: "local", Label: "local (dgraph localhost:9080)"},
		{Name: "other", Label: "other (dgraph localhost:9090)"},
	}
	got := dedupeGraphOptions(input)
	if len(got) != 2 {
		t.Fatalf("expected 2 entries, got %d", len(got))
	}
	if got[0].Name != "local" {
		t.Fatalf("expected first entry local, got %q", got[0].Name)
	}
	if got[1].Name != "other" {
		t.Fatalf("expected second entry other, got %q", got[1].Name)
	}
}
