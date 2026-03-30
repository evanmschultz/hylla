// Package llm provides tests for the embedded LLM metadata catalog.
package llm

import "testing"

// TestLoadEmbeddedCatalog verifies both embedded metadata files load together.
func TestLoadEmbeddedCatalog(t *testing.T) {
	t.Parallel()
	catalog, err := LoadEmbeddedCatalog()
	if err != nil {
		t.Fatalf("load embedded catalog: %v", err)
	}
	if err := catalog.Validate(); err != nil {
		t.Fatalf("validate embedded catalog: %v", err)
	}
	if len(catalog.Structured.Models) == 0 {
		t.Fatalf("expected structured models to load")
	}
	if len(catalog.Pricing.Entries) == 0 {
		t.Fatalf("expected pricing entries to load")
	}
	if _, ok := catalog.MatchStructuredModel("openai", "gpt-4o-mini-2024-07-18"); !ok {
		t.Fatalf("expected structured catalog to match openai gpt-4o-mini-2024-07-18")
	}
	if _, ok := catalog.MatchModelPricing("openai", string(PricingOperationCompletion), "gpt-4o"); !ok {
		t.Fatalf("expected pricing catalog to match openai gpt-4o")
	}
}
