// Package anthropic provides integration tests for the Anthropic enrichment adapter.
package anthropic

import (
	"context"
	"os"
	"strings"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
)

const (
	// anthropicKeyEnv is the Anthropic API key env var.
	anthropicKeyEnv = "ANTHROPIC_API_KEY"
	// liveLLMEnv gates live LLM tests behind an explicit opt-in.
	liveLLMEnv = "HYLLA_LLM_LIVE"
	// anthropicSummaryModelEnv overrides the summary model for live tests.
	anthropicSummaryModelEnv = "HYLLA_ANTHROPIC_SUMMARY_MODEL"
)

// TestClient_Summarize_Live exercises real Anthropic summarization.
func TestClient_Summarize_Live(t *testing.T) {
	if strings.TrimSpace(os.Getenv(liveLLMEnv)) == "" {
		t.Skip("HYLLA_LLM_LIVE not set; skipping live Anthropic test")
	}
	apiKey := strings.TrimSpace(os.Getenv(anthropicKeyEnv))
	if apiKey == "" {
		t.Fatalf("ANTHROPIC_API_KEY not set; live Anthropic test requires it")
	}

	model := envOrDefault(anthropicSummaryModelEnv, "claude-3-5-haiku-latest")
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
}

// envOrDefault returns the trimmed env var or a fallback.
func envOrDefault(key, fallback string) string {
	value := strings.TrimSpace(os.Getenv(key))
	if value == "" {
		return fallback
	}
	return value
}
