// Package llm provides embedded metadata for LLM capabilities.
package llm

import (
	"context"
	"embed"
	"encoding/json"
	"fmt"
	"slices"
	"strings"
)

// PricingOperation identifies the request kind billed by one pricing entry.
type PricingOperation string

const (
	// PricingOperationCompletion identifies completion/chat style requests.
	PricingOperationCompletion PricingOperation = "completion"
	// PricingOperationEmbedding identifies embedding requests.
	PricingOperationEmbedding PricingOperation = "embedding"
)

// PricingMode names how one pricing entry should be interpreted.
type PricingMode string

const (
	// PricingModeStatic reports a direct fixed price for one exact model.
	PricingModeStatic PricingMode = "static"
	// PricingModeStaticPattern reports a fixed price for a wildcard model family.
	PricingModeStaticPattern PricingMode = "static_pattern"
	// PricingModeDynamicByModel reports that the exact routed model determines the live price.
	PricingModeDynamicByModel PricingMode = "dynamic_by_model"
	// PricingModeProviderReportedDynamic reports that the provider response should supply authoritative cost.
	PricingModeProviderReportedDynamic PricingMode = "provider_reported_dynamic"
	// PricingModeUnlistedCurrently reports a model still used by Hylla but not currently listed by the provider.
	PricingModeUnlistedCurrently PricingMode = "unlisted_currently"
	// PricingModeUnresolvedCurrentPricing reports that current public pricing is not yet attributable with confidence.
	PricingModeUnresolvedCurrentPricing PricingMode = "unresolved_current_pricing"
	// PricingModeConfigOverrideRequired reports that the user must supply explicit pricing overrides.
	PricingModeConfigOverrideRequired PricingMode = "config_override_required"
)

// ModelPricingCatalog captures per-model pricing metadata used for cost estimation and runtime reporting.
type ModelPricingCatalog struct {
	// SchemaVersion identifies the JSON schema version for the catalog payload.
	SchemaVersion int `json:"schema_version"`
	// GeneratedAt records the catalog generation date when available.
	GeneratedAt string `json:"generated_at,omitempty"`
	// Currency names the billing currency for catalog entries.
	Currency string `json:"currency"`
	// Notes captures catalog-level annotations.
	Notes []string `json:"notes,omitempty"`
	// RateKeySemantics documents the meaning of per-million rate keys.
	RateKeySemantics map[string]string `json:"rate_key_semantics,omitempty"`
	// Sources maps source identifiers to evidence URLs.
	Sources map[string]string `json:"sources,omitempty"`
	// Entries enumerates pricing entries for providers and models.
	Entries []ModelPricingEntry `json:"entries"`
}

// ModelPricingEntry captures one pricing row for a provider/model combination.
type ModelPricingEntry struct {
	// ProviderType identifies the provider registry type.
	ProviderType string `json:"provider_type"`
	// Operation identifies the request kind (completion|embedding).
	Operation string `json:"operation"`
	// ModelID identifies one exact model identifier when present.
	ModelID string `json:"model_id,omitempty"`
	// ModelPattern identifies wildcard model matches when exact IDs are not stable.
	ModelPattern string `json:"model_pattern,omitempty"`
	// Aliases lists alternate identifiers that should resolve to this entry.
	Aliases []string `json:"aliases,omitempty"`
	// PricingMode names the pricing policy used for this entry.
	PricingMode PricingMode `json:"pricing_mode"`
	// RatesPerMillion stores normalized USD-per-1M-token rates keyed by token class.
	RatesPerMillion *ModelPricingRatesPerMillion `json:"rates_per_million,omitempty"`
	// SourceKeys lists the source identifiers backing the entry.
	SourceKeys []string `json:"source_keys,omitempty"`
	// ProviderRefHints lists likely Hylla provider refs that can resolve to this entry.
	ProviderRefHints []string `json:"provider_ref_hints,omitempty"`
	// Notes captures entry-specific annotations.
	Notes string `json:"notes,omitempty"`
}

// ModelPricingRatesPerMillion stores normalized USD-per-1M-token rates.
type ModelPricingRatesPerMillion struct {
	// Input is the standard billed input token rate.
	Input float64 `json:"input,omitempty"`
	// CachedInput is the standard cached input token rate.
	CachedInput float64 `json:"cached_input,omitempty"`
	// Output is the standard billed output token rate.
	Output float64 `json:"output,omitempty"`
	// CacheRead is the cache-read token rate for providers that split read/write billing.
	CacheRead float64 `json:"cache_read,omitempty"`
	// CacheWrite is the cache-write token rate for providers that publish a single write tier.
	CacheWrite float64 `json:"cache_write,omitempty"`
	// CacheWrite5m is the cache-write token rate for 5-minute TTL tiers.
	CacheWrite5m float64 `json:"cache_write_5m,omitempty"`
	// CacheWrite1h is the cache-write token rate for 1-hour TTL tiers.
	CacheWrite1h float64 `json:"cache_write_1h,omitempty"`
}

// modelPricingFS embeds the catalog JSON payload.
//
//go:embed model_pricing.json
var modelPricingFS embed.FS

// LoadModelPricingCatalog returns the current pricing catalog from the shared metadata store.
func LoadModelPricingCatalog() (ModelPricingCatalog, error) {
	return DefaultMetadataStore().LoadModelPricingCatalog(context.Background())
}

// Validate verifies the pricing catalog has the required fields and well-formed entries.
func (c ModelPricingCatalog) Validate() error {
	if c.SchemaVersion <= 0 {
		return fmt.Errorf("model pricing catalog missing schema_version")
	}
	if strings.TrimSpace(c.Currency) == "" {
		return fmt.Errorf("model pricing catalog missing currency")
	}
	if len(c.Entries) == 0 {
		return fmt.Errorf("model pricing catalog has no entries")
	}
	for i, entry := range c.Entries {
		if err := validateModelPricingEntry(entry, i); err != nil {
			return err
		}
	}
	return nil
}

// MatchModelPricing finds the first pricing entry that matches provider type, operation, and model ID.
func MatchModelPricing(providerType, operation, modelID string, catalog ModelPricingCatalog) (ModelPricingEntry, bool) {
	providerType = strings.ToLower(strings.TrimSpace(providerType))
	operation = strings.ToLower(strings.TrimSpace(operation))
	modelID = strings.TrimSpace(modelID)
	if providerType == "" || operation == "" || modelID == "" {
		return ModelPricingEntry{}, false
	}
	for _, entry := range catalog.Entries {
		if strings.ToLower(strings.TrimSpace(entry.ProviderType)) != providerType {
			continue
		}
		if strings.ToLower(strings.TrimSpace(entry.Operation)) != operation {
			continue
		}
		if pricingModelMatches(entry, modelID) {
			return entry, true
		}
	}
	return ModelPricingEntry{}, false
}

// loadEmbeddedModelPricingCatalog loads and validates the embedded pricing catalog payload.
func loadEmbeddedModelPricingCatalog() (ModelPricingCatalog, error) {
	raw, err := modelPricingFS.ReadFile("model_pricing.json")
	if err != nil {
		return ModelPricingCatalog{}, fmt.Errorf("read model pricing: %w", err)
	}
	return decodeModelPricingCatalog(raw)
}

// decodeModelPricingCatalog parses and validates one pricing catalog payload.
func decodeModelPricingCatalog(raw []byte) (ModelPricingCatalog, error) {
	var catalog ModelPricingCatalog
	if err := json.Unmarshal(raw, &catalog); err != nil {
		return ModelPricingCatalog{}, fmt.Errorf("decode model pricing: %w", err)
	}
	if err := catalog.Validate(); err != nil {
		return ModelPricingCatalog{}, err
	}
	return catalog, nil
}

// validateModelPricingEntry validates one pricing catalog entry.
func validateModelPricingEntry(entry ModelPricingEntry, index int) error {
	if strings.TrimSpace(entry.ProviderType) == "" {
		return fmt.Errorf("model pricing entry %d missing provider_type", index)
	}
	if strings.TrimSpace(entry.Operation) == "" {
		return fmt.Errorf("model pricing entry %d missing operation", index)
	}
	switch PricingOperation(strings.TrimSpace(entry.Operation)) {
	case PricingOperationCompletion, PricingOperationEmbedding:
	default:
		return fmt.Errorf("model pricing entry %d has unsupported operation %q", index, entry.Operation)
	}
	if strings.TrimSpace(entry.ModelID) == "" && strings.TrimSpace(entry.ModelPattern) == "" {
		return fmt.Errorf("model pricing entry %d missing model_id or model_pattern", index)
	}
	if strings.TrimSpace(entry.ModelID) != "" && strings.TrimSpace(entry.ModelPattern) != "" {
		return fmt.Errorf("model pricing entry %d cannot set both model_id and model_pattern", index)
	}
	if strings.TrimSpace(string(entry.PricingMode)) == "" {
		return fmt.Errorf("model pricing entry %d missing pricing_mode", index)
	}
	switch entry.PricingMode {
	case PricingModeStatic, PricingModeStaticPattern:
		if entry.RatesPerMillion == nil {
			return fmt.Errorf("model pricing entry %d missing rates_per_million", index)
		}
	case PricingModeDynamicByModel,
		PricingModeProviderReportedDynamic,
		PricingModeUnlistedCurrently,
		PricingModeUnresolvedCurrentPricing,
		PricingModeConfigOverrideRequired:
		// Dynamic/config-driven entries may omit concrete numeric rates.
	default:
		return fmt.Errorf("model pricing entry %d has unsupported pricing_mode %q", index, entry.PricingMode)
	}
	if entry.RatesPerMillion != nil {
		if err := validateModelPricingRatesPerMillion(*entry.RatesPerMillion, index); err != nil {
			return err
		}
	}
	for i, key := range entry.SourceKeys {
		if strings.TrimSpace(key) == "" {
			return fmt.Errorf("model pricing entry %d has empty source_keys[%d]", index, i)
		}
	}
	for i, hint := range entry.ProviderRefHints {
		if strings.TrimSpace(hint) == "" {
			return fmt.Errorf("model pricing entry %d has empty provider_ref_hints[%d]", index, i)
		}
	}
	return nil
}

// validateModelPricingRatesPerMillion verifies one per-million rate set.
func validateModelPricingRatesPerMillion(rates ModelPricingRatesPerMillion, index int) error {
	for key, value := range map[string]float64{
		"input":          rates.Input,
		"cached_input":   rates.CachedInput,
		"output":         rates.Output,
		"cache_read":     rates.CacheRead,
		"cache_write":    rates.CacheWrite,
		"cache_write_5m": rates.CacheWrite5m,
		"cache_write_1h": rates.CacheWrite1h,
	} {
		if value < 0 {
			return fmt.Errorf("model pricing entry %d has negative rate %q", index, key)
		}
	}
	return nil
}

// pricingModelMatches reports whether one pricing entry matches a requested model ID.
func pricingModelMatches(entry ModelPricingEntry, modelID string) bool {
	if strings.TrimSpace(entry.ModelID) != "" && modelMatches(entry.ModelID, modelID) {
		return true
	}
	if len(entry.Aliases) > 0 && slices.ContainsFunc(entry.Aliases, func(alias string) bool {
		return modelMatches(alias, modelID)
	}) {
		return true
	}
	if strings.TrimSpace(entry.ModelPattern) != "" && modelMatches(entry.ModelPattern, modelID) {
		return true
	}
	return false
}
