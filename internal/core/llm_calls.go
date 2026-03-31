// Package core holds language-agnostic domain types shared across services.
package core

import "time"

// LLMOperation identifies the provider call kind used during enrichment.
type LLMOperation string

const (
	// LLMOperationSummary identifies one summary-generation call.
	LLMOperationSummary LLMOperation = "summary"
	// LLMOperationEmbedding identifies one embedding-generation call.
	LLMOperationEmbedding LLMOperation = "embedding"
)

// LLMCallRecord captures one persisted provider call plus Hylla run context.
type LLMCallRecord struct {
	// CallKey is the stable per-run call identifier used for persistence.
	CallKey string `json:"call_key"`
	// ArtifactRef scopes the call to one artifact lineage branch.
	ArtifactRef ArtifactRef `json:"artifact_ref"`
	// RunID ties the call to one ingest or enrichment run.
	RunID string `json:"run_id"`
	// Operation identifies summary or embedding work.
	Operation LLMOperation `json:"operation"`
	// ProviderType records the normalized provider type.
	ProviderType string `json:"provider_type,omitempty"`
	// ProviderRef records the configured provider registry ref when known.
	ProviderRef string `json:"provider_ref,omitempty"`
	// ModelRequested records the configured model requested by Hylla.
	ModelRequested string `json:"model_requested,omitempty"`
	// ModelReported records the provider-reported model identifier.
	ModelReported string `json:"model_reported,omitempty"`
	// RequestID records a provider request identifier when available.
	RequestID string `json:"request_id,omitempty"`
	// OperationTelemetry records normalized usage and cost metadata for the call.
	OperationTelemetry LLMResponseTelemetry `json:"operation_telemetry"`
	// TargetNodeType records the dominant node kind associated with the call.
	TargetNodeType EnrichmentNodeType `json:"target_node_type,omitempty"`
	// TargetIDs records the node IDs associated with the call.
	TargetIDs []string `json:"target_ids,omitempty"`
	// RecordedAt records when Hylla observed the completed provider call.
	RecordedAt time.Time `json:"recorded_at"`
}

// LLMRunReport captures the completed provider calls and aggregate totals for one run.
type LLMRunReport struct {
	// LatestRun records the aggregate usage and cost totals for the run.
	LatestRun RunCostTotals `json:"latest_run"`
	// Calls records every successful provider call observed during the run.
	Calls []LLMCallRecord `json:"calls,omitempty"`
}
