// Package cli wires CLI commands to application services.
package cli

import "testing"

// TestStringSliceValue verifies repeated flag collection.
func TestStringSliceValue(t *testing.T) {
	var values []string
	value := newStringSliceValue(&values)
	if err := value.Set("graph-a"); err != nil {
		t.Fatalf("Set: %v", err)
	}
	if err := value.Set("graph-b"); err != nil {
		t.Fatalf("Set: %v", err)
	}
	if len(values) != 2 {
		t.Fatalf("expected 2 values, got %d", len(values))
	}
	if value.String() != "graph-a,graph-b" {
		t.Fatalf("string = %q", value.String())
	}
}
