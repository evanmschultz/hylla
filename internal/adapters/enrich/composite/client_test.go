// Package composite provides tests for the composite enrichment adapter.
package composite

import (
	"context"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// stubSummarizer records summarize calls for tests.
type stubSummarizer struct {
	calls  int
	result core.SummaryResult
	err    error
}

// Summarize returns the configured result and records the call.
func (s *stubSummarizer) Summarize(ctx context.Context, req core.SummaryRequest) (core.SummaryResult, error) {
	_ = ctx
	_ = req
	s.calls++
	return s.result, s.err
}

// stubEmbedder records embedding calls for tests.
type stubEmbedder struct {
	calls  int
	result core.EmbeddingResult
	err    error
}

// Embed returns the configured result and records the call.
func (e *stubEmbedder) Embed(ctx context.Context, req core.EmbeddingRequest) (core.EmbeddingResult, error) {
	_ = ctx
	_ = req
	e.calls++
	return e.result, e.err
}

// TestClient_Summarize_Delegates verifies summarization delegates to the summarizer.
func TestClient_Summarize_Delegates(t *testing.T) {
	summarizer := &stubSummarizer{result: core.SummaryResult{Text: "ok", Model: "m"}}
	embedder := &stubEmbedder{}
	client, err := NewClient(summarizer, embedder)
	if err != nil {
		t.Fatalf("new client: %v", err)
	}
	result, err := client.Summarize(context.Background(), core.SummaryRequest{Prompt: "hi"})
	if err != nil {
		t.Fatalf("summarize: %v", err)
	}
	if result.Text != "ok" {
		t.Fatalf("unexpected summary: %q", result.Text)
	}
	if summarizer.calls != 1 {
		t.Fatalf("expected summarizer calls=1 got %d", summarizer.calls)
	}
}

// TestClient_Embed_Delegates verifies embedding delegates to the embedder.
func TestClient_Embed_Delegates(t *testing.T) {
	embedder := &stubEmbedder{result: core.EmbeddingResult{Vectors: [][]float32{{1, 2}}, Model: "e"}}
	client, err := NewClient(&stubSummarizer{}, embedder)
	if err != nil {
		t.Fatalf("new client: %v", err)
	}
	result, err := client.Embed(context.Background(), core.EmbeddingRequest{Inputs: []string{"x"}})
	if err != nil {
		t.Fatalf("embed: %v", err)
	}
	if len(result.Vectors) != 1 {
		t.Fatalf("unexpected vectors length: %d", len(result.Vectors))
	}
	if embedder.calls != 1 {
		t.Fatalf("expected embedder calls=1 got %d", embedder.calls)
	}
}

// TestNewClient_RejectsNil verifies nil dependencies are rejected.
func TestNewClient_RejectsNil(t *testing.T) {
	if _, err := NewClient(nil, &stubEmbedder{}); err == nil {
		t.Fatalf("expected error for nil summarizer")
	}
	if _, err := NewClient(&stubSummarizer{}, nil); err == nil {
		t.Fatalf("expected error for nil embedder")
	}
}
