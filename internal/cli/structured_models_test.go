// Package cli provides tests for structured model enforcement.
package cli

import (
	"context"
	"errors"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// stubEnrichmentPort implements ports.EnrichmentPort for tests.
type stubEnrichmentPort struct {
	summarize func(ctx context.Context, req core.SummaryRequest) (core.SummaryResult, error)
	embed     func(ctx context.Context, req core.EmbeddingRequest) (core.EmbeddingResult, error)
}

// Summarize returns the stubbed summary response.
func (s stubEnrichmentPort) Summarize(ctx context.Context, req core.SummaryRequest) (core.SummaryResult, error) {
	if s.summarize == nil {
		return core.SummaryResult{}, errors.New("summarize not set")
	}
	return s.summarize(ctx, req)
}

// Embed returns the stubbed embedding response.
func (s stubEnrichmentPort) Embed(ctx context.Context, req core.EmbeddingRequest) (core.EmbeddingResult, error) {
	if s.embed == nil {
		return core.EmbeddingResult{}, errors.New("embed not set")
	}
	return s.embed(ctx, req)
}

// TestStructuredModelGuard_NewNilProvider verifies nil enrichment port errors.
func TestStructuredModelGuard_NewNilProvider(t *testing.T) {
	if _, err := newStructuredModelGuard("openai", nil); err == nil {
		t.Fatalf("expected error for nil enrichment port")
	}
}

// TestStructuredModelGuard_NilReceiver verifies nil receiver guards return errors.
func TestStructuredModelGuard_NilReceiver(t *testing.T) {
	var guard *structuredModelGuard
	if _, err := guard.Summarize(context.Background(), core.SummaryRequest{}); err == nil {
		t.Fatalf("expected summarize error for nil guard")
	}
	if _, err := guard.Embed(context.Background(), core.EmbeddingRequest{}); err == nil {
		t.Fatalf("expected embed error for nil guard")
	}
}

// TestStructuredModelGuard_RejectsUnknownModel verifies allowlist enforcement.
func TestStructuredModelGuard_RejectsUnknownModel(t *testing.T) {
	guard, err := newStructuredModelGuard("openai", stubEnrichmentPort{
		summarize: func(context.Context, core.SummaryRequest) (core.SummaryResult, error) {
			return core.SummaryResult{Text: "ok"}, nil
		},
		embed: func(context.Context, core.EmbeddingRequest) (core.EmbeddingResult, error) {
			return core.EmbeddingResult{}, nil
		},
	})
	if err != nil {
		t.Fatalf("create guard: %v", err)
	}
	_, err = guard.Summarize(context.Background(), core.SummaryRequest{
		Model:  "unknown-model",
		Schema: &core.StructuredOutputSchema{Name: "summary"},
	})
	if err == nil {
		t.Fatalf("expected allowlist error for unknown model")
	}
}

// TestStructuredModelGuard_AllowsKnownModel verifies allowlisted models pass through.
func TestStructuredModelGuard_AllowsKnownModel(t *testing.T) {
	guard, err := newStructuredModelGuard("openai", stubEnrichmentPort{
		summarize: func(context.Context, core.SummaryRequest) (core.SummaryResult, error) {
			return core.SummaryResult{Text: "ok"}, nil
		},
		embed: func(context.Context, core.EmbeddingRequest) (core.EmbeddingResult, error) {
			return core.EmbeddingResult{}, nil
		},
	})
	if err != nil {
		t.Fatalf("create guard: %v", err)
	}
	result, err := guard.Summarize(context.Background(), core.SummaryRequest{
		Model:  "gpt-4o-mini-2024-07-18",
		Schema: &core.StructuredOutputSchema{Name: "summary"},
	})
	if err != nil {
		t.Fatalf("expected allowlisted model to pass, got %v", err)
	}
	if result.Text != "ok" {
		t.Fatalf("expected summary result, got %q", result.Text)
	}
}

// TestStructuredModelGuard_SkipsWhenSchemaNil verifies the guard does not enforce without a schema.
func TestStructuredModelGuard_SkipsWhenSchemaNil(t *testing.T) {
	called := false
	guard, err := newStructuredModelGuard("openai", stubEnrichmentPort{
		summarize: func(context.Context, core.SummaryRequest) (core.SummaryResult, error) {
			called = true
			return core.SummaryResult{Text: "ok"}, nil
		},
		embed: func(context.Context, core.EmbeddingRequest) (core.EmbeddingResult, error) {
			return core.EmbeddingResult{}, nil
		},
	})
	if err != nil {
		t.Fatalf("create guard: %v", err)
	}
	_, err = guard.Summarize(context.Background(), core.SummaryRequest{Model: "unknown-model"})
	if err != nil {
		t.Fatalf("expected no error without schema, got %v", err)
	}
	if !called {
		t.Fatalf("expected summarizer to be invoked")
	}
}

// TestStructuredModelGuard_EmbedDelegates verifies embed calls are delegated.
func TestStructuredModelGuard_EmbedDelegates(t *testing.T) {
	guard, err := newStructuredModelGuard("openai", stubEnrichmentPort{
		summarize: func(context.Context, core.SummaryRequest) (core.SummaryResult, error) {
			return core.SummaryResult{Text: "ok"}, nil
		},
		embed: func(context.Context, core.EmbeddingRequest) (core.EmbeddingResult, error) {
			return core.EmbeddingResult{Vectors: [][]float32{{1, 2, 3}}}, nil
		},
	})
	if err != nil {
		t.Fatalf("create guard: %v", err)
	}
	result, err := guard.Embed(context.Background(), core.EmbeddingRequest{Model: "embed"})
	if err != nil {
		t.Fatalf("embed: %v", err)
	}
	if len(result.Vectors) != 1 {
		t.Fatalf("expected embed vectors, got %#v", result.Vectors)
	}
}
