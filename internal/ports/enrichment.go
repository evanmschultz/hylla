// Package ports defines the interfaces that decouple core behavior from adapters.
package ports

import (
	"context"

	"github.com/evanmschultz/hylla/internal/core"
)

// EnrichmentPort summarizes content and generates embeddings via an external provider.
type EnrichmentPort interface {
	// Summarize generates a summary from the provided prompt.
	Summarize(ctx context.Context, req core.SummaryRequest) (core.SummaryResult, error)
	// Embed generates embeddings for the provided inputs.
	Embed(ctx context.Context, req core.EmbeddingRequest) (core.EmbeddingResult, error)
}
