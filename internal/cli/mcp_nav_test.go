// Package cli provides tests for graph navigation helpers.
package cli

import "testing"

// TestDedupeGraphNav verifies graph nav dedupe behavior.
func TestDedupeGraphNav(t *testing.T) {
	raw := []byte(`{"data":{"nav":[{"id":"root","artifact_ref":"repo@main","code.depends_on":[{"id":"child","artifact_ref":"repo@main"},{"id":"child","artifact_ref":"repo@main"}]}]}}`)
	results, dedupe, err := dedupeGraphNav(raw, "code.depends_on")
	if err != nil {
		t.Fatalf("dedupeGraphNav: %v", err)
	}
	if len(results) != 2 {
		t.Fatalf("expected 2 unique results, got %d", len(results))
	}
	if dedupe.Total != 3 || dedupe.Unique != 2 || dedupe.Duplicates != 1 {
		t.Fatalf("unexpected dedupe counts: %#v", dedupe)
	}
}
