// Package llm provides tests for model pricing helpers.
package llm

import "testing"

// TestLoadModelPricingCatalog verifies the embedded pricing catalog loads.
func TestLoadModelPricingCatalog(t *testing.T) {
	t.Parallel()
	catalog, err := LoadModelPricingCatalog()
	if err != nil {
		t.Fatalf("load model pricing catalog: %v", err)
	}
	if len(catalog.Entries) == 0 {
		t.Fatalf("expected model pricing catalog to have entries")
	}
	entry, ok := MatchModelPricing("openai", string(PricingOperationCompletion), "gpt-5.2", catalog)
	if !ok {
		t.Fatalf("expected openai gpt-5.2 pricing entry to load")
	}
	if entry.RatesPerMillion == nil || entry.RatesPerMillion.Input <= 0 {
		t.Fatalf("expected openai gpt-5.2 input rate to be present")
	}
}

// TestModelPricingCatalog_Validate_AllowsDynamicEntries verifies rate-less dynamic entries validate.
func TestModelPricingCatalog_Validate_AllowsDynamicEntries(t *testing.T) {
	t.Parallel()
	catalog := ModelPricingCatalog{
		SchemaVersion: 1,
		GeneratedAt:   "2026-03-29",
		Currency:      "USD",
		Entries: []ModelPricingEntry{
			{
				ProviderType: "google",
				Operation:    string(PricingOperationCompletion),
				ModelPattern: "gemini-*",
				PricingMode:  PricingModeDynamicByModel,
				SourceKeys:   []string{"google_vertex_pricing"},
			},
			{
				ProviderType: "openai-compat",
				Operation:    string(PricingOperationEmbedding),
				ModelID:      "qwen3-embedding:8b",
				PricingMode:  PricingModeConfigOverrideRequired,
				SourceKeys:   []string{"manual"},
			},
		},
	}
	if err := catalog.Validate(); err != nil {
		t.Fatalf("validate dynamic catalog: %v", err)
	}
}

// TestModelPricingCatalog_Match verifies exact, alias, and pattern pricing matches.
func TestModelPricingCatalog_Match(t *testing.T) {
	t.Parallel()
	catalog := ModelPricingCatalog{
		SchemaVersion: 1,
		GeneratedAt:   "2026-03-29",
		Currency:      "USD",
		Entries: []ModelPricingEntry{
			{
				ProviderType: "openai",
				Operation:    string(PricingOperationCompletion),
				ModelID:      "gpt-4o",
				Aliases:      []string{"gpt-4o-2024-08-06"},
				PricingMode:  PricingModeStatic,
				RatesPerMillion: &ModelPricingRatesPerMillion{
					Input:       2.5,
					Output:      10,
					CachedInput: 1.25,
				},
				SourceKeys: []string{"openai_pricing"},
			},
			{
				ProviderType: "openrouter",
				Operation:    string(PricingOperationCompletion),
				ModelPattern: "openai/gpt-4o*",
				PricingMode:  PricingModeStaticPattern,
				RatesPerMillion: &ModelPricingRatesPerMillion{
					Input:  1.1,
					Output: 2.2,
				},
				SourceKeys: []string{"openrouter_models_api"},
			},
		},
	}
	entry, ok := MatchModelPricing("openai", string(PricingOperationCompletion), "gpt-4o-2024-08-06", catalog)
	if !ok {
		t.Fatalf("expected alias match to succeed")
	}
	if entry.ModelID != "gpt-4o" {
		t.Fatalf("alias match returned %q, want %q", entry.ModelID, "gpt-4o")
	}
	entry, ok = MatchModelPricing("openrouter", string(PricingOperationCompletion), "openai/gpt-4o-2024-11-20", catalog)
	if !ok {
		t.Fatalf("expected pattern match to succeed")
	}
	if entry.ModelPattern != "openai/gpt-4o*" {
		t.Fatalf("pattern match returned %q, want %q", entry.ModelPattern, "openai/gpt-4o*")
	}
}
