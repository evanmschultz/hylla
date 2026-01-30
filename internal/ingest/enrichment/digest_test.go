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
	first, err := InputDigest(core.EnrichmentNodeBlock, core.BlockKindFunc, "func", "content", "docstring", context, external)
	if err != nil {
		t.Fatalf("digest: %v", err)
	}
	second, err := InputDigest(core.EnrichmentNodeBlock, core.BlockKindFunc, "func", "content", "docstring", context, external)
	if err != nil {
		t.Fatalf("digest: %v", err)
	}
	if first != second {
		t.Fatalf("expected stable digest, got %s vs %s", first, second)
	}
}

// TestInputDigest_DocstringChanges verifies docstring updates affect the digest.
func TestInputDigest_DocstringChanges(t *testing.T) {
	context := map[string]string{"a": "one"}
	external := map[string]string{}
	first, err := InputDigest(core.EnrichmentNodeBlock, core.BlockKindFunc, "func", "content", "docstring-a", context, external)
	if err != nil {
		t.Fatalf("digest: %v", err)
	}
	second, err := InputDigest(core.EnrichmentNodeBlock, core.BlockKindFunc, "func", "content", "docstring-b", context, external)
	if err != nil {
		t.Fatalf("digest: %v", err)
	}
	if first == second {
		t.Fatalf("expected digest to change when docstring changes")
	}
}
