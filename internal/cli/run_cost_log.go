package cli

import "github.com/evanmschultz/hylla/internal/core"

// appendRunCostLogFields appends one run-total summary in the structured log field shape used by compact log rendering.
func appendRunCostLogFields(fields []any, totals *core.RunCostTotals) []any {
	if totals == nil {
		return fields
	}
	return append(fields,
		"summary_calls", totals.SummaryCalls,
		"embedding_calls", totals.EmbeddingCalls,
		"estimated_cost_usd", totals.Costs.EstimatedUSD,
		"provider_reported_cost_usd", totals.Costs.ProviderReportedUSD,
		"reconciled_cost_usd", totals.Costs.ReconciledUSD,
		"usage_total_tokens", totals.Usage.TotalTokens,
	)
}
