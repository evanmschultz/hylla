// Package composite provides an enrichment adapter that splits summary and embedding providers.
package composite

import (
	"context"
	"fmt"

	"github.com/evanmschultz/hylla/internal/core"
)

// Summarizer generates summaries from prompt content.
type Summarizer interface {
	// Summarize generates a summary from the provided prompt.
	Summarize(ctx context.Context, req core.SummaryRequest) (core.SummaryResult, error)
}

// Embedder generates embeddings for input text.
type Embedder interface {
	// Embed generates embeddings for the provided inputs.
	Embed(ctx context.Context, req core.EmbeddingRequest) (core.EmbeddingResult, error)
}

// Client delegates summaries and embeddings to separate providers.
type Client struct {
	summarizer Summarizer
	embedder   Embedder
}

// NewClient constructs a composite enrichment adapter.
func NewClient(summarizer Summarizer, embedder Embedder) (*Client, error) {
	if summarizer == nil {
		return nil, fmt.Errorf("summarizer is nil")
	}
	if embedder == nil {
		return nil, fmt.Errorf("embedder is nil")
	}
	return &Client{summarizer: summarizer, embedder: embedder}, nil
}

// Summarize delegates summary generation to the configured summarizer.
func (c *Client) Summarize(ctx context.Context, req core.SummaryRequest) (core.SummaryResult, error) {
	if c == nil {
		return core.SummaryResult{}, fmt.Errorf("composite client is nil")
	}
	if c.summarizer == nil {
		return core.SummaryResult{}, fmt.Errorf("summarizer is nil")
	}
	return c.summarizer.Summarize(ctx, req)
}

// Embed delegates embedding generation to the configured embedder.
func (c *Client) Embed(ctx context.Context, req core.EmbeddingRequest) (core.EmbeddingResult, error) {
	if c == nil {
		return core.EmbeddingResult{}, fmt.Errorf("composite client is nil")
	}
	if c.embedder == nil {
		return core.EmbeddingResult{}, fmt.Errorf("embedder is nil")
	}
	return c.embedder.Embed(ctx, req)
}
