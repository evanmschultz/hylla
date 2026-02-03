// Package core holds language-agnostic domain types shared across services.
package core

// EnrichmentStatus labels the lifecycle state of an enrichment run.
type EnrichmentStatus string

const (
	// EnrichmentStatusRunning reports an enrichment run is in progress.
	EnrichmentStatusRunning EnrichmentStatus = "running"
	// EnrichmentStatusComplete reports an enrichment run finished successfully.
	EnrichmentStatusComplete EnrichmentStatus = "complete"
	// EnrichmentStatusFailed reports an enrichment run terminated with an error.
	EnrichmentStatusFailed EnrichmentStatus = "failed"
	// EnrichmentStatusSkipped reports enrichment was intentionally skipped.
	EnrichmentStatusSkipped EnrichmentStatus = "skipped"
)
