//go:build llm_live
// +build llm_live

// Package cli provides live Fantasy adapter tests.
package cli

import (
	"context"
	"encoding/json"
	"os"
	"strings"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
)

const liveLLMEnv = "HYLLA_LLM_LIVE"

// TestFantasyLiveProviders exercises configured Fantasy providers for summary and embeddings.
func TestFantasyLiveProviders(t *testing.T) {
	if strings.TrimSpace(os.Getenv(liveLLMEnv)) == "" {
		t.Skip("HYLLA_LLM_LIVE not set; skipping live Fantasy test")
	}

	config, err := ResolveConfig(GlobalOptions{})
	if err != nil {
		t.Fatalf("resolve config: %v", err)
	}
	if strings.TrimSpace(config.Enrichment.ProviderRef) == "" {
		t.Fatalf("enrichment provider_ref is required for live tests")
	}
	if strings.TrimSpace(config.Embedding.ProviderRef) == "" {
		t.Fatalf("embedding provider_ref is required for live tests")
	}

	factory := newProviderFactory(&stubLogger{}, config)
	summaryRef, err := resolveSummaryProviderRef(inspectOptions{}, config)
	if err != nil {
		t.Fatalf("resolve summary provider_ref: %v", err)
	}
	embedRef, err := resolveEmbeddingProviderRef(config)
	if err != nil {
		t.Fatalf("resolve embedding provider_ref: %v", err)
	}

	summarizer, _, err := factory.buildSummaryProvider(summaryRef)
	if err != nil {
		t.Fatalf("build summary provider: %v", err)
	}
	embedder, err := factory.buildEmbeddingProvider(embedRef)
	if err != nil {
		t.Fatalf("build embedding provider: %v", err)
	}

	summaryModel := resolveSummaryModel(inspectOptions{}, config)
	if strings.TrimSpace(summaryModel) == "" {
		t.Fatalf("summary model is empty")
	}
	embedModel := resolveEmbeddingModel(inspectOptions{}, config)
	if strings.TrimSpace(embedModel) == "" {
		t.Fatalf("embedding model is empty")
	}

	schema := core.StructuredOutputSchema{
		Name:        "summary",
		Description: "summary output",
		Required:    []string{"summary"},
		Properties: map[string]any{
			"summary": map[string]any{"type": "string"},
		},
	}

	ctx, cancel := context.WithTimeout(context.Background(), 60*time.Second)
	defer cancel()
	result, err := summarizer.Summarize(ctx, core.SummaryRequest{
		Prompt:      "Summarize: Hylla is a code intelligence system.",
		Model:       summaryModel,
		MaxTokens:   config.Enrichment.MaxTokens,
		Temperature: config.Enrichment.Temperature,
		Timeout:     0,
		RetryMax:    config.Enrichment.RetryMax,
		Schema:      &schema,
	})
	if err != nil {
		t.Fatalf("live summary: %v", err)
	}
	if strings.TrimSpace(result.Text) == "" {
		t.Fatalf("expected summary text")
	}
	var payload map[string]any
	if err := json.Unmarshal([]byte(result.Text), &payload); err != nil {
		t.Fatalf("summary payload invalid JSON: %v", err)
	}
	summaryValue, ok := payload["summary"].(string)
	if !ok || strings.TrimSpace(summaryValue) == "" {
		t.Fatalf("summary payload missing summary field")
	}

	embedResult, err := embedder.Embed(ctx, core.EmbeddingRequest{
		Model:      embedModel,
		Inputs:     []string{"Hylla code intelligence"},
		Timeout:    config.Embedding.Timeout,
		RetryMax:   config.Embedding.RetryMax,
		Dimensions: config.Embedding.Dimensions,
	})
	if err != nil {
		t.Fatalf("live embed: %v", err)
	}
	if len(embedResult.Vectors) == 0 {
		t.Fatalf("expected embedding vectors")
	}
}
