// Package cli verifies history-oriented CLI helpers and renderers.
package cli

import (
	"context"
	"strings"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestRunHistoryArtifacts_PrintsArtifactRollups verifies artifact history renders decoded cost rollups.
func TestRunHistoryArtifacts_PrintsArtifactRollups(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{
		queryResponse: []byte(`{"repos":[{"artifact_ref":"github.com/evanmschultz/hylla@main","branch":"main","enrichment_mode":"embeddings_only","enrichment_status":"complete","processed_at":"2026-03-31T20:00:00Z","llm_cost_summary":"{\"latest_run\":{\"run_id\":\"inspect-01\",\"embedding_calls\":2,\"costs\":{\"estimated_usd\":0.0123},\"updated_at\":\"2026-03-31T20:00:00Z\"},\"lineage\":{\"embedding_calls\":4,\"costs\":{\"estimated_usd\":0.0345},\"updated_at\":\"2026-03-31T20:00:00Z\"}}"}]}`),
	}
	runner := &Runner{
		logger:  &stubLogger{},
		storage: storage,
		config:  core.Config{Dgraph: core.DgraphConfig{Addr: "localhost:9080"}},
	}
	output, err := captureStdout(func() error {
		return runner.runHistoryArtifacts(context.Background(), nil)
	})
	if err != nil {
		t.Fatalf("runHistoryArtifacts: %v", err)
	}
	if !strings.Contains(output, "Stored artifact lineages") {
		t.Fatalf("expected artifact history table, got %q", output)
	}
	if !strings.Contains(output, "inspect-01") || !strings.Contains(output, "$0.0123") || !strings.Contains(output, "$0.0345") {
		t.Fatalf("expected decoded cost rollups, got %q", output)
	}
}

// TestRunHistoryArtifact_PrintsMetadataAndCost verifies one artifact detail render.
func TestRunHistoryArtifact_PrintsMetadataAndCost(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{
		loadRepoMetadata: core.ArtifactMetadata{
			ArtifactRef:         core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"},
			ArtifactSubpath:     ".",
			CurrentSnapshot:     7,
			IngestSnapshot:      7,
			SourceURL:           "https://github.com/evanmschultz/hylla.git",
			EnrichmentMode:      core.EnrichmentModeEmbeddingsOnly,
			EnrichmentStatus:    core.EnrichmentStatusComplete,
			LastEmbeddingCommit: "abcdef1234567890",
			ProcessedAt:         time.Date(2026, 3, 31, 20, 0, 0, 0, time.UTC),
			LLMCostSummary:      `{"latest_run":{"run_id":"inspect-02","embedding_calls":3,"costs":{"estimated_usd":0.0042},"updated_at":"2026-03-31T20:00:00Z"}}`,
		},
		loadRepoMetadataOK: true,
	}
	runner := &Runner{
		logger:  &stubLogger{},
		storage: storage,
		config:  core.Config{Dgraph: core.DgraphConfig{Addr: "localhost:9080"}},
	}
	output, err := captureStdout(func() error {
		return runner.runHistoryArtifact(context.Background(), []string{"--artifact-ref", "github.com/evanmschultz/hylla@main"})
	})
	if err != nil {
		t.Fatalf("runHistoryArtifact: %v", err)
	}
	if !strings.Contains(output, "Stored artifact metadata") || !strings.Contains(output, "LLM cost") {
		t.Fatalf("expected metadata and llm cost sections, got %q", output)
	}
	if !strings.Contains(output, "inspect-02") || !strings.Contains(output, "$0.0042") {
		t.Fatalf("expected latest run cost details, got %q", output)
	}
}

// TestRunHistoryRuns_PrintsAggregatedRuns verifies durable run history list rendering.
func TestRunHistoryRuns_PrintsAggregatedRuns(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{
		queryResponse: []byte(`{"calls":[
			{"artifact_ref":"github.com/evanmschultz/hylla@main","run_id":"inspect-03","call_key":"summary-01","llm_operation":"summary","provider_type":"openai","provider_ref":"openai","model_requested":"gpt-4.1-mini","model_reported":"gpt-4.1-mini","pricing_mode":"standard","pricing_version":"2026-03-31","cost_source":"computed","input_tokens":120,"output_tokens":60,"total_tokens":180,"estimated_cost_usd":0.0011,"provider_reported_cost_usd":0.0012,"target_node_type":"block","target_ids":["block/a"],"recorded_at":"2026-03-31T20:00:00Z"},
			{"artifact_ref":"github.com/evanmschultz/hylla@main","run_id":"inspect-03","call_key":"embedding-01","llm_operation":"embedding","provider_type":"openai","provider_ref":"openai","model_requested":"text-embedding-3-small","model_reported":"text-embedding-3-small","pricing_mode":"standard","pricing_version":"2026-03-31","cost_source":"computed","input_tokens":300,"total_tokens":300,"estimated_input_count":8,"estimated_cost_usd":0.0003,"target_node_type":"block","target_ids":["block/a","block/b"],"recorded_at":"2026-03-31T20:00:01Z"}
		]}`),
		loadRepoMetadata:   core.ArtifactMetadata{ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"}},
		loadRepoMetadataOK: true,
	}
	runner := &Runner{
		logger:  &stubLogger{},
		storage: storage,
		config:  core.Config{Dgraph: core.DgraphConfig{Addr: "localhost:9080"}},
	}
	output, err := captureStdout(func() error {
		return runner.runHistoryRuns(context.Background(), []string{"--artifact-ref", "github.com/evanmschultz/hylla@main"})
	})
	if err != nil {
		t.Fatalf("runHistoryRuns: %v", err)
	}
	if !strings.Contains(output, "Historical LLM runs for github.com/evanmschultz/hylla@main") {
		t.Fatalf("expected run history title, got %q", output)
	}
	if !strings.Contains(output, "inspect-03") || !strings.Contains(output, "s:1 e:1") || !strings.Contains(output, "$0.0014") {
		t.Fatalf("expected aggregated run details, got %q", output)
	}
}

// TestRunHistoryRun_PrintsCallDetails verifies one run detail render includes per-call rows.
func TestRunHistoryRun_PrintsCallDetails(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{
		queryResponse: []byte(`{"calls":[
			{"artifact_ref":"github.com/evanmschultz/hylla@main","run_id":"inspect-04","call_key":"summary-02","llm_operation":"summary","provider_type":"openai","provider_ref":"openai","model_requested":"gpt-4.1-mini","model_reported":"gpt-4.1-mini","request_id":"req-123","pricing_mode":"standard","pricing_version":"2026-03-31","cost_source":"computed","input_tokens":100,"output_tokens":20,"total_tokens":120,"estimated_cost_usd":0.0009,"provider_reported_cost_usd":0.0010,"target_node_type":"block","target_ids":["block/a"],"recorded_at":"2026-03-31T20:00:00Z"},
			{"artifact_ref":"github.com/evanmschultz/hylla@main","run_id":"inspect-04","call_key":"embedding-02","llm_operation":"embedding","provider_type":"openai","provider_ref":"openai","model_requested":"text-embedding-3-small","model_reported":"text-embedding-3-small","pricing_mode":"standard","pricing_version":"2026-03-31","cost_source":"computed","input_tokens":200,"total_tokens":200,"estimated_cost_usd":0.0002,"target_node_type":"package","target_ids":["pkg/a"],"recorded_at":"2026-03-31T20:00:01Z"}
		]}`),
	}
	runner := &Runner{
		logger:  &stubLogger{},
		storage: storage,
		config:  core.Config{Dgraph: core.DgraphConfig{Addr: "localhost:9080"}},
	}
	output, err := captureStdout(func() error {
		return runner.runHistoryRun(context.Background(), []string{"--run-id", "inspect-04"})
	})
	if err != nil {
		t.Fatalf("runHistoryRun: %v", err)
	}
	if !strings.Contains(output, "Run totals") || !strings.Contains(output, "Provider calls") {
		t.Fatalf("expected run detail sections, got %q", output)
	}
	if !strings.Contains(output, "summary-02") || !strings.Contains(output, "embedding-02") || !strings.Contains(output, "block:1") {
		t.Fatalf("expected per-call details, got %q", output)
	}
}

// TestRenderInspectCompletionSummary_PrintsFinalRunMetadata verifies inspect completion summary rendering.
func TestRenderInspectCompletionSummary_PrintsFinalRunMetadata(t *testing.T) {
	t.Parallel()
	totals := &core.RunCostTotals{
		RunID:          "inspect-05",
		SummaryCalls:   1,
		EmbeddingCalls: 2,
		Usage: core.UsageTotals{
			InputTokens:  500,
			OutputTokens: 120,
			TotalTokens:  620,
		},
		Costs: core.CostTotals{
			EstimatedUSD:        0.0042,
			ProviderReportedUSD: 0.0045,
		},
		UpdatedAt: time.Date(2026, 3, 31, 20, 0, 0, 0, time.UTC),
	}
	calls := []core.LLMCallRecord{
		{
			CallKey:       "summary-03",
			ArtifactRef:   core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"},
			RunID:         "inspect-05",
			Operation:     core.LLMOperationSummary,
			ProviderRef:   "openai",
			ModelReported: "gpt-4.1-mini",
			OperationTelemetry: core.LLMResponseTelemetry{
				PricingMode: "standard",
				CostSource:  core.CostSourceComputed,
				Usage:       core.UsageTotals{TotalTokens: 300},
				Costs:       core.CostTotals{EstimatedUSD: 0.003},
			},
			RecordedAt: time.Date(2026, 3, 31, 20, 0, 0, 0, time.UTC),
		},
	}
	output, err := captureStdout(func() error {
		return renderInspectCompletionSummary(core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"}, "inspect-05", core.EnrichmentModeFull, 7, "abcdef1234567890", totals, calls)
	})
	if err != nil {
		t.Fatalf("renderInspectCompletionSummary: %v", err)
	}
	if !strings.Contains(output, "Completed run") || !strings.Contains(output, "inspect-05") || !strings.Contains(output, "$0.0042") {
		t.Fatalf("expected final run metadata summary, got %q", output)
	}
	if !strings.Contains(output, "LLM lanes") || !strings.Contains(output, "summary") {
		t.Fatalf("expected llm lane table, got %q", output)
	}
}

// TestHistoryFailuresText_InvalidIsRenderedAsSummarySubset verifies invalid payloads render as a summary-failure subset, not a peer bucket.
func TestHistoryFailuresText_InvalidIsRenderedAsSummarySubset(t *testing.T) {
	t.Parallel()

	got := historyFailuresText(925, 0, 925)
	want := "summary total 925 (invalid subset 925)"
	if got != want {
		t.Fatalf("historyFailuresText = %q, want %q", got, want)
	}
}

// TestMaybeRenderInspectCompletionSummary_Suppressed verifies TUI and external runtime flows can suppress the non-TUI laslig summary.
func TestMaybeRenderInspectCompletionSummary_Suppressed(t *testing.T) {
	output, err := captureStdout(func() error {
		return maybeRenderInspectCompletionSummary(
			inspectOptions{SuppressCompletionSummary: true},
			core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"},
			"inspect-06",
			core.EnrichmentModeStructuralOnly,
			7,
			"abcdef1234567890",
			nil,
			nil,
		)
	})
	if err != nil {
		t.Fatalf("maybeRenderInspectCompletionSummary: %v", err)
	}
	if strings.TrimSpace(output) != "" {
		t.Fatalf("expected suppressed completion summary to write nothing, got %q", output)
	}
}
