// Package openai provides integration tests for the OpenAI enrichment adapter.
package openai

import (
	"context"
	"os"
	"strings"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
)

const (
	// openAIKeyEnv is the OpenAI API key env var.
	openAIKeyEnv = "OPENAI_API_KEY"
	// liveLLMEnv gates live LLM tests behind an explicit opt-in.
	liveLLMEnv = "HYLLA_LLM_LIVE"
	// openAISummaryModelEnv overrides the summary model for live tests.
	openAISummaryModelEnv = "HYLLA_OPENAI_SUMMARY_MODEL"
	// openAIEmbeddingModelEnv overrides the embedding model for live tests.
	openAIEmbeddingModelEnv = "HYLLA_OPENAI_EMBED_MODEL"
)

// TestClient_SummarizeAndEmbed_Live exercises real OpenAI summarization and embeddings.
func TestClient_SummarizeAndEmbed_Live(t *testing.T) {
	if strings.TrimSpace(os.Getenv(liveLLMEnv)) == "" {
		t.Skip("HYLLA_LLM_LIVE not set; skipping live OpenAI test")
	}
	apiKey := strings.TrimSpace(os.Getenv(openAIKeyEnv))
	if apiKey == "" {
		t.Fatalf("OPENAI_API_KEY not set; live OpenAI test requires it")
	}

	model := envOrDefault(openAISummaryModelEnv, "gpt-4o-mini")
	embedModel := envOrDefault(openAIEmbeddingModelEnv, "text-embedding-3-small")
	client, err := NewClient(apiKey)
	if err != nil {
		t.Fatalf("new client: %v", err)
	}

	ctx, cancel := context.WithTimeout(context.Background(), 45*time.Second)
	defer cancel()

	summary, err := client.Summarize(ctx, core.SummaryRequest{
		Model:       model,
		Prompt:      "Summarize in one sentence: Hylla ingests Go code into a graph database for dependency-aware search.",
		Timeout:     30 * time.Second,
		MaxTokens:   64,
		Temperature: 0.2,
	})
	if err != nil {
		t.Fatalf("summarize: %v", err)
	}
	if strings.TrimSpace(summary.Text) == "" {
		t.Fatalf("summary text is empty")
	}

	embeddings, err := client.Embed(ctx, core.EmbeddingRequest{
		Model:   embedModel,
		Inputs:  []string{summary.Text},
		Timeout: 30 * time.Second,
	})
	if err != nil {
		t.Fatalf("embed: %v", err)
	}
	if len(embeddings.Vectors) != 1 {
		t.Fatalf("expected 1 embedding, got %d", len(embeddings.Vectors))
	}
	if len(embeddings.Vectors[0]) == 0 {
		t.Fatalf("embedding vector is empty")
	}
}

// envOrDefault returns the trimmed env var or a fallback.
func envOrDefault(key, fallback string) string {
	value := strings.TrimSpace(os.Getenv(key))
	if value == "" {
		return fallback
	}
	return value
}
