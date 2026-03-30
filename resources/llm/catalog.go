// Package llm provides embedded metadata for LLM capabilities.
package llm

import "fmt"

// Catalog combines the structured-output allowlist and model pricing catalog.
type Catalog struct {
	// Structured holds the structured-output allowlist.
	Structured StructuredModelAllowlist
	// Pricing holds the model pricing catalog.
	Pricing ModelPricingCatalog
}

// LoadEmbeddedCatalog loads both embedded metadata files.
func LoadEmbeddedCatalog() (Catalog, error) {
	structured, err := loadEmbeddedStructuredModelAllowlist()
	if err != nil {
		return Catalog{}, err
	}
	pricing, err := loadEmbeddedModelPricingCatalog()
	if err != nil {
		return Catalog{}, err
	}
	return Catalog{
		Structured: structured,
		Pricing:    pricing,
	}, nil
}

// Validate verifies both catalog components.
func (c Catalog) Validate() error {
	if err := c.Structured.Validate(); err != nil {
		return fmt.Errorf("structured catalog: %w", err)
	}
	if err := c.Pricing.Validate(); err != nil {
		return fmt.Errorf("pricing catalog: %w", err)
	}
	return nil
}

// MatchStructuredModel finds the first structured-output entry in the catalog.
func (c Catalog) MatchStructuredModel(providerType, modelID string) (StructuredModel, bool) {
	return MatchStructuredModel(providerType, modelID, c.Structured)
}

// ContextWindowForStructuredModel returns the context window for one structured-output entry.
func (c Catalog) ContextWindowForStructuredModel(providerType, modelID string) (int, bool) {
	return ContextWindowForStructuredModel(providerType, modelID, c.Structured)
}

// MatchModelPricing finds the first pricing entry in the catalog.
func (c Catalog) MatchModelPricing(providerType, operation, modelID string) (ModelPricingEntry, bool) {
	return MatchModelPricing(providerType, operation, modelID, c.Pricing)
}
