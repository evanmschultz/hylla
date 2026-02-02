// Package core holds language-agnostic domain types shared across services.
package core

// Enrichment mode constants describe which enrichments were executed.
const (
	// EnrichmentModeStructuralOnly skips all LLM enrichment.
	EnrichmentModeStructuralOnly = "structural_only"
	// EnrichmentModeEmbeddingsOnly runs embeddings without summaries.
	EnrichmentModeEmbeddingsOnly = "embeddings_only"
	// EnrichmentModeFull runs summaries and embeddings.
	EnrichmentModeFull = "full_enrichment"
)

// Embedding mode constants describe which embeddings are available.
const (
	// EmbeddingModeNone reports that embeddings were not generated.
	EmbeddingModeNone = ""
	// EmbeddingModeContentDocstring reports content + docstring embeddings are available.
	EmbeddingModeContentDocstring = "content_docstring"
	// EmbeddingModeSummaryContentDocstring reports summary + content + docstring embeddings are available.
	EmbeddingModeSummaryContentDocstring = "summary_content_docstring"
)
