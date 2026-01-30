// Package enrichment provides tests for digest helpers.
package enrichment

import (
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestInputDigest_Deterministic verifies digest stability across map order.
func TestInputDigest_Deterministic(t *testing.T) {
	context := map[string]string{
		"b": "two",
		"a": "one",
	}
	external := map[string]string{
		"z": "doc",
	}
	first, err := InputDigest(core.EnrichmentNodeBlock, core.BlockKindFunc, "func", "content", context, external)
	if err != nil {
		t.Fatalf("digest: %v", err)
	}
	second, err := InputDigest(core.EnrichmentNodeBlock, core.BlockKindFunc, "func", "content", context, external)
	if err != nil {
		t.Fatalf("digest: %v", err)
	}
	if first != second {
		t.Fatalf("expected stable digest, got %s vs %s", first, second)
	}
}
