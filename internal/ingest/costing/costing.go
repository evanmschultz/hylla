// Package costing computes normalized LLM cost estimates from usage telemetry.
package costing

import (
	"fmt"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/resources/llm"
)

// ApplyPricingEstimate enriches one telemetry record with pricing-catalog metadata and computed cost when available.
func ApplyPricingEstimate(telemetry core.LLMResponseTelemetry) (core.LLMResponseTelemetry, error) {
	if !telemetry.HasData() {
		return telemetry, nil
	}
	catalog, err := llm.LoadModelPricingCatalog()
	if err != nil {
		return telemetry, fmt.Errorf("load model pricing catalog: %w", err)
	}
	telemetry.PricingVersion = pricingVersion(catalog)
	modelID := strings.TrimSpace(telemetry.ModelReported)
	if modelID == "" {
		modelID = strings.TrimSpace(telemetry.ModelRequested)
	}
	if modelID == "" || strings.TrimSpace(telemetry.ProviderType) == "" || strings.TrimSpace(telemetry.Operation) == "" {
		return telemetry, nil
	}
	entry, ok := llm.MatchModelPricing(strings.TrimSpace(telemetry.ProviderType), strings.TrimSpace(telemetry.Operation), modelID, catalog)
	if !ok {
		return telemetry, nil
	}
	telemetry.PricingMode = string(entry.PricingMode)
	if entry.RatesPerMillion != nil {
		telemetry.Costs.EstimatedUSD = estimateFromRates(telemetry.Usage, *entry.RatesPerMillion)
		if telemetry.Costs.EstimatedUSD > 0 && telemetry.CostSource == core.CostSourceUnknown {
			telemetry.CostSource = core.CostSourceComputed
		}
	}
	if telemetry.Costs.ProviderReportedUSD > 0 {
		telemetry.CostSource = core.CostSourceProviderResponse
	}
	return telemetry, nil
}

// pricingVersion builds a compact catalog version string for persisted telemetry.
func pricingVersion(catalog llm.ModelPricingCatalog) string {
	generatedAt := strings.TrimSpace(catalog.GeneratedAt)
	if generatedAt == "" {
		return fmt.Sprintf("schema:%d", catalog.SchemaVersion)
	}
	return fmt.Sprintf("schema:%d@%s", catalog.SchemaVersion, generatedAt)
}

// estimateFromRates computes one estimated USD total from usage totals and one pricing entry.
func estimateFromRates(usage core.UsageTotals, rates llm.ModelPricingRatesPerMillion) float64 {
	inputTokens := usage.InputTokens
	cacheTokens := usage.CacheReadTokens + usage.CacheWriteTokens
	if hasCacheSpecificRates(rates) {
		inputTokens -= cacheTokens
		if inputTokens < 0 {
			inputTokens = 0
		}
	}
	total := usdPerMillion(inputTokens, rates.Input)
	total += usdPerMillion(usage.OutputTokens, rates.Output)
	if rates.CachedInput > 0 {
		total += usdPerMillion(cacheTokens, rates.CachedInput)
	} else {
		total += usdPerMillion(usage.CacheReadTokens, rates.CacheRead)
		switch {
		case rates.CacheWrite > 0:
			total += usdPerMillion(usage.CacheWriteTokens, rates.CacheWrite)
		case rates.CacheWrite5m > 0:
			total += usdPerMillion(usage.CacheWriteTokens, rates.CacheWrite5m)
		case rates.CacheWrite1h > 0:
			total += usdPerMillion(usage.CacheWriteTokens, rates.CacheWrite1h)
		}
	}
	return total
}

// hasCacheSpecificRates reports whether one rate card splits cached-token billing from normal input billing.
func hasCacheSpecificRates(rates llm.ModelPricingRatesPerMillion) bool {
	return rates.CachedInput > 0 || rates.CacheRead > 0 || rates.CacheWrite > 0 || rates.CacheWrite5m > 0 || rates.CacheWrite1h > 0
}

// usdPerMillion converts one per-million-token rate into a concrete USD amount.
func usdPerMillion(tokens int64, rate float64) float64 {
	if tokens <= 0 || rate <= 0 {
		return 0
	}
	return (float64(tokens) / 1_000_000.0) * rate
}
