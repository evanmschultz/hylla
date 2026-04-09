package cli

import (
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestAppendRunCostLogFields_NilLeavesFieldsUntouched verifies absent run totals do not mutate existing log fields.
func TestAppendRunCostLogFields_NilLeavesFieldsUntouched(t *testing.T) {
	t.Parallel()

	base := []any{"artifact_ref", "github.com/example/repo@main"}
	got := appendRunCostLogFields(append([]any(nil), base...), nil)
	if len(got) != len(base) {
		t.Fatalf("field count = %d, want %d", len(got), len(base))
	}
	for index := range base {
		if got[index] != base[index] {
			t.Fatalf("field %d = %#v, want %#v", index, got[index], base[index])
		}
	}
}

// TestAppendRunCostLogFields_AppendsRunTotals verifies the shared completion-log helper emits the compact-log cost fields.
func TestAppendRunCostLogFields_AppendsRunTotals(t *testing.T) {
	t.Parallel()

	got := appendRunCostLogFields([]any{"run_id", "inspect-01"}, &core.RunCostTotals{
		SummaryCalls:           12,
		EmbeddingCalls:         34,
		SummaryFailures:        2,
		EmbeddingFailures:      1,
		InvalidSummaryPayloads: 3,
		EnrichmentTargets:      55,
		Summarized:             40,
		Reused:                 10,
		Degraded:               5,
		DurationMS:             123456,
		Usage: core.UsageTotals{
			InputTokens:  4321,
			OutputTokens: 1357,
			TotalTokens:  5678,
		},
		Costs: core.CostTotals{
			EstimatedUSD:        0.1234,
			ProviderReportedUSD: 0.1201,
			ReconciledUSD:       0.1201,
		},
	})

	wantPairs := map[string]any{
		"run_id":                     "inspect-01",
		"summary_calls":              12,
		"embedding_calls":            34,
		"summary_failures":           2,
		"embedding_failures":         1,
		"invalid_summary_payloads":   3,
		"enrichment_targets":         55,
		"summarized":                 40,
		"enrichment_reused":          10,
		"degraded":                   5,
		"duration_ms":                int64(123456),
		"estimated_cost_usd":         0.1234,
		"provider_reported_cost_usd": 0.1201,
		"reconciled_cost_usd":        0.1201,
		"usage_input_tokens":         int64(4321),
		"usage_output_tokens":        int64(1357),
		"usage_total_tokens":         int64(5678),
	}
	if len(got)%2 != 0 {
		t.Fatalf("expected key/value field pairs, got %#v", got)
	}
	pairs := make(map[string]any, len(got)/2)
	for index := 0; index < len(got); index += 2 {
		key, ok := got[index].(string)
		if !ok {
			t.Fatalf("field key %d is %T, want string", index, got[index])
		}
		pairs[key] = got[index+1]
	}
	for key, want := range wantPairs {
		if gotValue, ok := pairs[key]; !ok || gotValue != want {
			t.Fatalf("field %q = %#v (present=%v), want %#v", key, gotValue, ok, want)
		}
	}
}
