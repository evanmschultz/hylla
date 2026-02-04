// Package core holds shared domain types and helpers.
package core

// ProgressPhase identifies the ingest phase that emits progress updates.
type ProgressPhase string

const (
	// ProgressPhaseEnrichment marks summary + embedding enrichment progress updates.
	ProgressPhaseEnrichment ProgressPhase = "enrichment"
	// ProgressPhaseEmbeddings marks embedding-only progress updates.
	ProgressPhaseEmbeddings ProgressPhase = "embeddings"
)

// ProgressUpdate reports ingest progress for long-running operations.
type ProgressUpdate struct {
	Phase     ProgressPhase // Phase describes the current ingest phase.
	Completed int           // Completed counts finished work items.
	Total     int           // Total is the total number of work items.
	Message   string        // Message provides a human-readable progress summary.
}

// ProgressReporter handles ingest progress updates as they occur.
type ProgressReporter func(ProgressUpdate)
