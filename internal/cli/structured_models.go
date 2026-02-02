// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"fmt"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
	"github.com/evanmschultz/hylla/resources/llm"
)

// structuredModelGuard enforces allowlisted structured-output models.
type structuredModelGuard struct {
	providerType string
	allowlist    llm.StructuredModelAllowlist
	next         ports.EnrichmentPort
}

// newStructuredModelGuard wraps an enrichment port with structured model enforcement.
func newStructuredModelGuard(providerType string, next ports.EnrichmentPort) (*structuredModelGuard, error) {
	if next == nil {
		return nil, fmt.Errorf("structured model guard requires an enrichment port")
	}
	allowlist, err := llm.LoadStructuredModelAllowlist()
	if err != nil {
		return nil, err
	}
	return &structuredModelGuard{
		providerType: strings.TrimSpace(providerType),
		allowlist:    allowlist,
		next:         next,
	}, nil
}

// Summarize validates structured output models before delegating to the provider.
func (g *structuredModelGuard) Summarize(ctx context.Context, req core.SummaryRequest) (core.SummaryResult, error) {
	if g == nil {
		return core.SummaryResult{}, fmt.Errorf("structured model guard is nil")
	}
	if req.Schema == nil {
		return g.next.Summarize(ctx, req)
	}
	model := strings.TrimSpace(req.Model)
	if model == "" {
		return core.SummaryResult{}, fmt.Errorf("structured output requires enrichment.model to be set")
	}
	providerType := strings.TrimSpace(g.providerType)
	if providerType == "" {
		return core.SummaryResult{}, fmt.Errorf("structured output requires a provider type")
	}
	if _, ok := llm.MatchStructuredModel(providerType, model, g.allowlist); !ok {
		return core.SummaryResult{}, fmt.Errorf("structured output model %q (provider_type %q) is not allowlisted; add it to resources/llm/structured_models.json", model, providerType)
	}
	return g.next.Summarize(ctx, req)
}

// Embed delegates embedding calls to the wrapped provider.
func (g *structuredModelGuard) Embed(ctx context.Context, req core.EmbeddingRequest) (core.EmbeddingResult, error) {
	if g == nil {
		return core.EmbeddingResult{}, fmt.Errorf("structured model guard is nil")
	}
	return g.next.Embed(ctx, req)
}
