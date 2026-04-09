// Package core holds language-agnostic domain types shared across services.
package core

import "time"

// CostSource identifies how one cost figure was obtained.
type CostSource string

const (
	// CostSourceUnknown reports that no authoritative or computed cost is available.
	CostSourceUnknown CostSource = "unknown"
	// CostSourceComputed reports that cost was computed from usage and pricing metadata.
	CostSourceComputed CostSource = "computed"
	// CostSourceProviderResponse reports that cost came directly from the provider response.
	CostSourceProviderResponse CostSource = "provider_response"
	// CostSourceReconciled reports that cost was reconciled from provider billing exports.
	CostSourceReconciled CostSource = "reconciled"
)

// UsageTotals captures token usage totals for one LLM call or one aggregated run.
type UsageTotals struct {
	InputTokens         int64 `json:"input_tokens,omitempty"`          // InputTokens records billed prompt/input tokens.
	OutputTokens        int64 `json:"output_tokens,omitempty"`         // OutputTokens records billed completion/output tokens.
	TotalTokens         int64 `json:"total_tokens,omitempty"`          // TotalTokens records total billed tokens when reported.
	ReasoningTokens     int64 `json:"reasoning_tokens,omitempty"`      // ReasoningTokens records provider-reported reasoning tokens.
	CacheReadTokens     int64 `json:"cache_read_tokens,omitempty"`     // CacheReadTokens records cached prompt read tokens.
	CacheWriteTokens    int64 `json:"cache_write_tokens,omitempty"`    // CacheWriteTokens records cache creation/write tokens.
	EstimatedInputCount int64 `json:"estimated_input_count,omitempty"` // EstimatedInputCount records how many logical inputs one call covered.
}

// Add returns the receiver plus the provided usage totals.
func (u UsageTotals) Add(other UsageTotals) UsageTotals {
	return UsageTotals{
		InputTokens:         u.InputTokens + other.InputTokens,
		OutputTokens:        u.OutputTokens + other.OutputTokens,
		TotalTokens:         u.TotalTokens + other.TotalTokens,
		ReasoningTokens:     u.ReasoningTokens + other.ReasoningTokens,
		CacheReadTokens:     u.CacheReadTokens + other.CacheReadTokens,
		CacheWriteTokens:    u.CacheWriteTokens + other.CacheWriteTokens,
		EstimatedInputCount: u.EstimatedInputCount + other.EstimatedInputCount,
	}
}

// IsZero reports whether every recorded usage field is zero.
func (u UsageTotals) IsZero() bool {
	return u == UsageTotals{}
}

// CostTotals captures dollar-denominated cost totals for one call or one aggregate.
type CostTotals struct {
	EstimatedUSD        float64 `json:"estimated_usd,omitempty"`         // EstimatedUSD records local pricing-derived cost.
	ProviderReportedUSD float64 `json:"provider_reported_usd,omitempty"` // ProviderReportedUSD records direct provider response cost.
	ReconciledUSD       float64 `json:"reconciled_usd,omitempty"`        // ReconciledUSD records later billing reconciliation.
}

// Add returns the receiver plus the provided cost totals.
func (c CostTotals) Add(other CostTotals) CostTotals {
	return CostTotals{
		EstimatedUSD:        c.EstimatedUSD + other.EstimatedUSD,
		ProviderReportedUSD: c.ProviderReportedUSD + other.ProviderReportedUSD,
		ReconciledUSD:       c.ReconciledUSD + other.ReconciledUSD,
	}
}

// IsZero reports whether every recorded cost field is zero.
func (c CostTotals) IsZero() bool {
	return c == CostTotals{}
}

// LLMResponseTelemetry captures provider usage and cost metadata for one completed call.
type LLMResponseTelemetry struct {
	ProviderType   string      `json:"provider_type,omitempty"`   // ProviderType records the normalized provider type.
	ProviderRef    string      `json:"provider_ref,omitempty"`    // ProviderRef records the configured provider registry key when known.
	ModelRequested string      `json:"model_requested,omitempty"` // ModelRequested records the requested model identifier.
	ModelReported  string      `json:"model_reported,omitempty"`  // ModelReported records the provider-reported model identifier.
	RequestID      string      `json:"request_id,omitempty"`      // RequestID records one provider request identifier when available.
	Operation      string      `json:"operation,omitempty"`       // Operation records completion|embedding.
	PricingMode    string      `json:"pricing_mode,omitempty"`    // PricingMode records the matched pricing strategy when known.
	PricingVersion string      `json:"pricing_version,omitempty"` // PricingVersion records the pricing catalog version used for estimates.
	CostSource     CostSource  `json:"cost_source,omitempty"`     // CostSource records the primary cost source for this telemetry row.
	Usage          UsageTotals `json:"usage,omitempty"`           // Usage records provider token usage totals.
	Costs          CostTotals  `json:"costs,omitempty"`           // Costs records estimated and provider-reported totals.
}

// HasData reports whether the telemetry contains any non-empty usage or cost information.
func (t LLMResponseTelemetry) HasData() bool {
	if !t.Usage.IsZero() || !t.Costs.IsZero() {
		return true
	}
	return t.ProviderType != "" || t.ProviderRef != "" || t.ModelRequested != "" || t.ModelReported != "" || t.RequestID != "" || t.PricingMode != "" || t.PricingVersion != ""
}

// RunCostTotals captures latest-run or lineage-wide LLM accounting totals.
type RunCostTotals struct {
	RunID                  string      `json:"run_id,omitempty"`                   // RunID records the run these totals summarize when scoped to one run.
	SummaryCalls           int         `json:"summary_calls,omitempty"`            // SummaryCalls records successful summary provider calls.
	EmbeddingCalls         int         `json:"embedding_calls,omitempty"`          // EmbeddingCalls records successful embedding provider calls.
	SummaryFailures        int         `json:"summary_failures,omitempty"`         // SummaryFailures records failed summary attempts, including invalid payload retries.
	EmbeddingFailures      int         `json:"embedding_failures,omitempty"`       // EmbeddingFailures records failed embedding attempts.
	InvalidSummaryPayloads int         `json:"invalid_summary_payloads,omitempty"` // InvalidSummaryPayloads records structured-summary payloads rejected after one provider response.
	EnrichmentTargets      int         `json:"enrichment_targets,omitempty"`       // EnrichmentTargets records how many work items the run attempted to enrich.
	Summarized             int         `json:"summarized,omitempty"`               // Summarized records how many work items produced fresh summaries.
	Reused                 int         `json:"reused,omitempty"`                   // Reused records how many work items reused prior enrichment output.
	Degraded               int         `json:"degraded,omitempty"`                 // Degraded records how many work items completed without one valid structured summary.
	DurationMS             int64       `json:"duration_ms,omitempty"`              // DurationMS records the latest run duration in milliseconds.
	Usage                  UsageTotals `json:"usage,omitempty"`                    // Usage aggregates token totals across all calls in scope.
	Costs                  CostTotals  `json:"costs,omitempty"`                    // Costs aggregates estimated and provider-reported totals across scope.
	UpdatedAt              time.Time   `json:"updated_at,omitempty"`               // UpdatedAt records when the totals were last updated.
}

// AddSummaryCall records one successful summary call in the aggregate.
func (r *RunCostTotals) AddSummaryCall(runID string, telemetry LLMResponseTelemetry, now time.Time) {
	if r == nil {
		return
	}
	r.RunID = runID
	r.SummaryCalls++
	r.Usage = r.Usage.Add(telemetry.Usage)
	r.Costs = r.Costs.Add(telemetry.Costs)
	if !now.IsZero() {
		r.UpdatedAt = now
	}
}

// AddEmbeddingCall records one successful embedding call in the aggregate.
func (r *RunCostTotals) AddEmbeddingCall(runID string, telemetry LLMResponseTelemetry, now time.Time) {
	if r == nil {
		return
	}
	r.RunID = runID
	r.EmbeddingCalls++
	r.Usage = r.Usage.Add(telemetry.Usage)
	r.Costs = r.Costs.Add(telemetry.Costs)
	if !now.IsZero() {
		r.UpdatedAt = now
	}
}

// AddSummaryFailure records one failed summary attempt in the aggregate.
func (r *RunCostTotals) AddSummaryFailure(runID string, now time.Time) {
	if r == nil {
		return
	}
	r.RunID = runID
	r.SummaryFailures++
	if !now.IsZero() {
		r.UpdatedAt = now
	}
}

// AddEmbeddingFailure records one failed embedding attempt in the aggregate.
func (r *RunCostTotals) AddEmbeddingFailure(runID string, now time.Time) {
	if r == nil {
		return
	}
	r.RunID = runID
	r.EmbeddingFailures++
	if !now.IsZero() {
		r.UpdatedAt = now
	}
}

// AddInvalidSummaryPayload records one rejected structured-summary payload.
func (r *RunCostTotals) AddInvalidSummaryPayload(runID string, now time.Time) {
	if r == nil {
		return
	}
	r.RunID = runID
	r.InvalidSummaryPayloads++
	if !now.IsZero() {
		r.UpdatedAt = now
	}
}

// SetRunOutcomes records the latest run outcome counts and duration.
func (r *RunCostTotals) SetRunOutcomes(runID string, targets int, summarized int, reused int, degraded int, duration time.Duration, now time.Time) {
	if r == nil {
		return
	}
	r.RunID = runID
	r.EnrichmentTargets = targets
	r.Summarized = summarized
	r.Reused = reused
	r.Degraded = degraded
	if duration > 0 {
		r.DurationMS = duration.Milliseconds()
	}
	if !now.IsZero() {
		r.UpdatedAt = now
	}
}

// AddTotals returns the receiver plus the provided totals.
func (r RunCostTotals) AddTotals(other RunCostTotals) RunCostTotals {
	return RunCostTotals{
		SummaryCalls:           r.SummaryCalls + other.SummaryCalls,
		EmbeddingCalls:         r.EmbeddingCalls + other.EmbeddingCalls,
		SummaryFailures:        r.SummaryFailures + other.SummaryFailures,
		EmbeddingFailures:      r.EmbeddingFailures + other.EmbeddingFailures,
		InvalidSummaryPayloads: r.InvalidSummaryPayloads + other.InvalidSummaryPayloads,
		EnrichmentTargets:      r.EnrichmentTargets + other.EnrichmentTargets,
		Summarized:             r.Summarized + other.Summarized,
		Reused:                 r.Reused + other.Reused,
		Degraded:               r.Degraded + other.Degraded,
		DurationMS:             r.DurationMS + other.DurationMS,
		Usage:                  r.Usage.Add(other.Usage),
		Costs:                  r.Costs.Add(other.Costs),
		UpdatedAt:              other.UpdatedAt,
	}
}

// IsZero reports whether the aggregate contains no recorded usage, cost, or call counts.
func (r RunCostTotals) IsZero() bool {
	return r.RunID == "" &&
		r.SummaryCalls == 0 &&
		r.EmbeddingCalls == 0 &&
		r.SummaryFailures == 0 &&
		r.EmbeddingFailures == 0 &&
		r.InvalidSummaryPayloads == 0 &&
		r.EnrichmentTargets == 0 &&
		r.Summarized == 0 &&
		r.Reused == 0 &&
		r.Degraded == 0 &&
		r.DurationMS == 0 &&
		r.Usage.IsZero() &&
		r.Costs.IsZero() &&
		r.UpdatedAt.IsZero()
}

// LLMCostSummary captures the latest-run and lineage-wide cost rollups for one artifact branch.
type LLMCostSummary struct {
	// LatestRun records the latest completed run totals for the artifact branch.
	LatestRun RunCostTotals `json:"latest_run"`
	// Lineage records cumulative spend totals across the lineage branch.
	Lineage RunCostTotals `json:"lineage"`
}

// IsZero reports whether neither the latest-run nor lineage rollup contains any values.
func (s LLMCostSummary) IsZero() bool {
	return s.LatestRun.IsZero() && s.Lineage.IsZero()
}
