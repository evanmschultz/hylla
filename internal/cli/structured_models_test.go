// Package cli provides tests for structured model enforcement.
package cli

import (
	"context"
	"errors"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/resources/llm"
)

// stubEnrichmentPort implements ports.EnrichmentPort for tests.
type stubEnrichmentPort struct {
	summarize       func(ctx context.Context, req core.SummaryRequest) (core.SummaryResult, error)
	summarizeStream func(ctx context.Context, req core.SummaryRequest, onDelta func(string) error) (core.SummaryResult, error)
	embed           func(ctx context.Context, req core.EmbeddingRequest) (core.EmbeddingResult, error)
}

// stubNonStreamingEnrichmentPort implements ports.EnrichmentPort without streaming support.
type stubNonStreamingEnrichmentPort struct {
	summarize func(ctx context.Context, req core.SummaryRequest) (core.SummaryResult, error)
	embed     func(ctx context.Context, req core.EmbeddingRequest) (core.EmbeddingResult, error)
}

// Summarize returns the stubbed summary response.
func (s stubNonStreamingEnrichmentPort) Summarize(ctx context.Context, req core.SummaryRequest) (core.SummaryResult, error) {
	if s.summarize == nil {
		return core.SummaryResult{}, errors.New("summarize not set")
	}
	return s.summarize(ctx, req)
}

// Embed returns the stubbed embedding response.
func (s stubNonStreamingEnrichmentPort) Embed(ctx context.Context, req core.EmbeddingRequest) (core.EmbeddingResult, error) {
	if s.embed == nil {
		return core.EmbeddingResult{}, errors.New("embed not set")
	}
	return s.embed(ctx, req)
}

// Summarize returns the stubbed summary response.
func (s stubEnrichmentPort) Summarize(ctx context.Context, req core.SummaryRequest) (core.SummaryResult, error) {
	if s.summarize == nil {
		return core.SummaryResult{}, errors.New("summarize not set")
	}
	return s.summarize(ctx, req)
}

// SummarizeStream returns the stubbed streaming summary response.
func (s stubEnrichmentPort) SummarizeStream(ctx context.Context, req core.SummaryRequest, onDelta func(string) error) (core.SummaryResult, error) {
	if s.summarizeStream == nil {
		return core.SummaryResult{}, errors.New("summarizeStream not set")
	}
	return s.summarizeStream(ctx, req, onDelta)
}

// Embed returns the stubbed embedding response.
func (s stubEnrichmentPort) Embed(ctx context.Context, req core.EmbeddingRequest) (core.EmbeddingResult, error) {
	if s.embed == nil {
		return core.EmbeddingResult{}, errors.New("embed not set")
	}
	return s.embed(ctx, req)
}

// testStructuredModelAllowlist returns a compact allowlist fixture for guard tests.
func testStructuredModelAllowlist() llm.StructuredModelAllowlist {
	return llm.StructuredModelAllowlist{
		Models: []llm.StructuredModel{
			{ProviderType: "openai", ModelID: "gpt-4o-mini-2024-07-18", ContextWindow: 128000},
		},
	}
}

// TestStructuredModelGuard_NewNilProvider verifies nil enrichment port errors.
func TestStructuredModelGuard_NewNilProvider(t *testing.T) {
	t.Parallel()
	if _, err := newStructuredModelGuard("openai", testStructuredModelAllowlist(), nil); err == nil {
		t.Fatalf("expected error for nil enrichment port")
	}
}

// TestStructuredModelGuard_NilReceiver verifies nil receiver guards return errors.
func TestStructuredModelGuard_NilReceiver(t *testing.T) {
	t.Parallel()
	var guard *structuredModelGuard
	if _, err := guard.Summarize(context.Background(), core.SummaryRequest{}); err == nil {
		t.Fatalf("expected summarize error for nil guard")
	}
	if _, err := guard.SummarizeStream(context.Background(), core.SummaryRequest{}, nil); err == nil {
		t.Fatalf("expected summarize stream error for nil guard")
	}
	if _, err := guard.Embed(context.Background(), core.EmbeddingRequest{}); err == nil {
		t.Fatalf("expected embed error for nil guard")
	}
}

// TestStructuredModelGuard_RejectsUnknownModel verifies allowlist enforcement.
func TestStructuredModelGuard_RejectsUnknownModel(t *testing.T) {
	t.Parallel()
	guard, err := newStructuredModelGuard("openai", testStructuredModelAllowlist(), stubEnrichmentPort{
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
	t.Parallel()
	guard, err := newStructuredModelGuard("openai", testStructuredModelAllowlist(), stubEnrichmentPort{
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
	t.Parallel()
	called := false
	guard, err := newStructuredModelGuard("openai", testStructuredModelAllowlist(), stubEnrichmentPort{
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
	t.Parallel()
	guard, err := newStructuredModelGuard("openai", testStructuredModelAllowlist(), stubEnrichmentPort{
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

// TestStructuredModelGuard_SummarizeStreamDelegates verifies stream summaries delegate to streaming adapters.
func TestStructuredModelGuard_SummarizeStreamDelegates(t *testing.T) {
	t.Parallel()
	deltas := make([]string, 0, 2)
	guard, err := newStructuredModelGuard("openai", testStructuredModelAllowlist(), stubEnrichmentPort{
		summarize: func(context.Context, core.SummaryRequest) (core.SummaryResult, error) {
			return core.SummaryResult{Text: "fallback"}, nil
		},
		summarizeStream: func(_ context.Context, _ core.SummaryRequest, onDelta func(string) error) (core.SummaryResult, error) {
			_ = onDelta("hello")
			_ = onDelta(" world")
			return core.SummaryResult{Text: "hello world"}, nil
		},
		embed: func(context.Context, core.EmbeddingRequest) (core.EmbeddingResult, error) {
			return core.EmbeddingResult{}, nil
		},
	})
	if err != nil {
		t.Fatalf("create guard: %v", err)
	}
	result, err := guard.SummarizeStream(context.Background(), core.SummaryRequest{Model: "gpt-4o-mini-2024-07-18"}, func(delta string) error {
		deltas = append(deltas, delta)
		return nil
	})
	if err != nil {
		t.Fatalf("summarize stream: %v", err)
	}
	if result.Text != "hello world" {
		t.Fatalf("result = %q, want %q", result.Text, "hello world")
	}
	if len(deltas) != 2 {
		t.Fatalf("delta count = %d, want 2", len(deltas))
	}
}

// TestStructuredModelGuard_SummarizeStreamFallback verifies non-streaming adapters fall back to Summarize.
func TestStructuredModelGuard_SummarizeStreamFallback(t *testing.T) {
	t.Parallel()
	called := false
	guard, err := newStructuredModelGuard("openai", testStructuredModelAllowlist(), stubNonStreamingEnrichmentPort{
		summarize: func(_ context.Context, _ core.SummaryRequest) (core.SummaryResult, error) {
			called = true
			return core.SummaryResult{Text: "fallback"}, nil
		},
		embed: func(context.Context, core.EmbeddingRequest) (core.EmbeddingResult, error) {
			return core.EmbeddingResult{}, nil
		},
	})
	if err != nil {
		t.Fatalf("create guard: %v", err)
	}
	result, err := guard.SummarizeStream(context.Background(), core.SummaryRequest{Model: "unknown-model"}, nil)
	if err != nil {
		t.Fatalf("summarize stream fallback: %v", err)
	}
	if !called {
		t.Fatalf("expected summarize fallback")
	}
	if result.Text != "fallback" {
		t.Fatalf("result = %q, want %q", result.Text, "fallback")
	}
}

// TestStructuredModelGuard_SummarizeStream_RejectsUnknownStructuredModel verifies schema validation on streaming paths.
func TestStructuredModelGuard_SummarizeStream_RejectsUnknownStructuredModel(t *testing.T) {
	t.Parallel()
	guard, err := newStructuredModelGuard("openai", testStructuredModelAllowlist(), stubEnrichmentPort{
		summarize: func(context.Context, core.SummaryRequest) (core.SummaryResult, error) {
			return core.SummaryResult{Text: "ok"}, nil
		},
		summarizeStream: func(context.Context, core.SummaryRequest, func(string) error) (core.SummaryResult, error) {
			return core.SummaryResult{Text: "ok"}, nil
		},
		embed: func(context.Context, core.EmbeddingRequest) (core.EmbeddingResult, error) {
			return core.EmbeddingResult{}, nil
		},
	})
	if err != nil {
		t.Fatalf("create guard: %v", err)
	}
	_, err = guard.SummarizeStream(context.Background(), core.SummaryRequest{
		Model:  "unknown-model",
		Schema: &core.StructuredOutputSchema{Name: "summary"},
	}, nil)
	if err == nil {
		t.Fatalf("expected allowlist error")
	}
}

// TestStructuredModelGuard_Summarize_RequiresModel verifies schema mode requires an explicit model.
func TestStructuredModelGuard_Summarize_RequiresModel(t *testing.T) {
	t.Parallel()
	guard, err := newStructuredModelGuard("openai", testStructuredModelAllowlist(), stubEnrichmentPort{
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
		Schema: &core.StructuredOutputSchema{Name: "summary"},
	})
	if err == nil {
		t.Fatalf("expected missing model error")
	}
}

// TestStructuredModelGuard_Summarize_RequiresProviderType verifies schema mode requires a provider type.
func TestStructuredModelGuard_Summarize_RequiresProviderType(t *testing.T) {
	t.Parallel()
	guard, err := newStructuredModelGuard("", testStructuredModelAllowlist(), stubEnrichmentPort{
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
		Model:  "gpt-4o-mini-2024-07-18",
		Schema: &core.StructuredOutputSchema{Name: "summary"},
	})
	if err == nil {
		t.Fatalf("expected missing provider type error")
	}
}

// TestStructuredModelGuard_SummarizeStream_RequiresModel verifies streaming schema mode requires an explicit model.
func TestStructuredModelGuard_SummarizeStream_RequiresModel(t *testing.T) {
	t.Parallel()
	guard, err := newStructuredModelGuard("openai", testStructuredModelAllowlist(), stubEnrichmentPort{
		summarize: func(context.Context, core.SummaryRequest) (core.SummaryResult, error) {
			return core.SummaryResult{Text: "ok"}, nil
		},
		summarizeStream: func(context.Context, core.SummaryRequest, func(string) error) (core.SummaryResult, error) {
			return core.SummaryResult{Text: "ok"}, nil
		},
		embed: func(context.Context, core.EmbeddingRequest) (core.EmbeddingResult, error) {
			return core.EmbeddingResult{}, nil
		},
	})
	if err != nil {
		t.Fatalf("create guard: %v", err)
	}
	_, err = guard.SummarizeStream(context.Background(), core.SummaryRequest{
		Schema: &core.StructuredOutputSchema{Name: "summary"},
	}, nil)
	if err == nil {
		t.Fatalf("expected missing model error")
	}
}

// TestStructuredModelGuard_SummarizeStream_RequiresProviderType verifies streaming schema mode requires a provider type.
func TestStructuredModelGuard_SummarizeStream_RequiresProviderType(t *testing.T) {
	t.Parallel()
	guard, err := newStructuredModelGuard("", testStructuredModelAllowlist(), stubEnrichmentPort{
		summarize: func(context.Context, core.SummaryRequest) (core.SummaryResult, error) {
			return core.SummaryResult{Text: "ok"}, nil
		},
		summarizeStream: func(context.Context, core.SummaryRequest, func(string) error) (core.SummaryResult, error) {
			return core.SummaryResult{Text: "ok"}, nil
		},
		embed: func(context.Context, core.EmbeddingRequest) (core.EmbeddingResult, error) {
			return core.EmbeddingResult{}, nil
		},
	})
	if err != nil {
		t.Fatalf("create guard: %v", err)
	}
	_, err = guard.SummarizeStream(context.Background(), core.SummaryRequest{
		Model:  "gpt-4o-mini-2024-07-18",
		Schema: &core.StructuredOutputSchema{Name: "summary"},
	}, nil)
	if err == nil {
		t.Fatalf("expected missing provider type error")
	}
}
