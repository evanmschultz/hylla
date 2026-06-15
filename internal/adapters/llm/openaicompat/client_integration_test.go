//go:build integration

package openaicompat_test

import (
	"context"
	"os"
	"testing"

	"github.com/evanmschultz/hylla/internal/adapters/llm/openaicompat"
)

// TestIntegration_Generate exercises Generate against a live Ollama instance.
//
// Required env vars:
//
//	OLLAMA_BASE_URL   — e.g. "http://localhost:11434/v1"
//	OLLAMA_CHAT_MODEL — e.g. "llama3.2"
//
// The test is skipped when either variable is absent so that `mage ci` (no
// Ollama) stays green.
func TestIntegration_Generate(t *testing.T) {
	baseURL := os.Getenv("OLLAMA_BASE_URL")
	chatModel := os.Getenv("OLLAMA_CHAT_MODEL")
	if baseURL == "" || chatModel == "" {
		t.Skip("OLLAMA_BASE_URL and OLLAMA_CHAT_MODEL not set; skipping live integration test")
	}

	c, err := openaicompat.NewClient(baseURL, "", chatModel)
	if err != nil {
		t.Fatalf("NewClient: %v", err)
	}

	ctx := context.Background()
	got, err := c.Generate(ctx, "Reply with exactly one word: yes")
	if err != nil {
		t.Fatalf("Generate returned error: %v", err)
	}
	if got == "" {
		t.Fatal("Generate returned empty string; want non-empty response")
	}
	t.Logf("Generate response (model=%s): %q", chatModel, got)
}

// TestIntegration_Embed exercises Embed against a live Ollama instance.
//
// Required env vars:
//
//	OLLAMA_BASE_URL    — e.g. "http://localhost:11434/v1"
//	OLLAMA_EMBED_MODEL — e.g. "nomic-embed-text"
//
// The test is skipped when either variable is absent.
func TestIntegration_Embed(t *testing.T) {
	baseURL := os.Getenv("OLLAMA_BASE_URL")
	embedModel := os.Getenv("OLLAMA_EMBED_MODEL")
	if baseURL == "" || embedModel == "" {
		t.Skip("OLLAMA_BASE_URL and OLLAMA_EMBED_MODEL not set; skipping live integration test")
	}

	c, err := openaicompat.NewClient(baseURL, "", embedModel)
	if err != nil {
		t.Fatalf("NewClient: %v", err)
	}

	inputs := []string{"hello world", "hylla is a knowledge graph engine"}
	ctx := context.Background()
	vecs, err := c.Embed(ctx, inputs)
	if err != nil {
		t.Fatalf("Embed returned error: %v", err)
	}
	if len(vecs) != len(inputs) {
		t.Fatalf("vector count: got %d, want %d", len(vecs), len(inputs))
	}
	if len(vecs[0]) == 0 {
		t.Fatal("first vector is empty; want non-empty embedding")
	}
	// All vectors must have the same dimension.
	dim := len(vecs[0])
	for i, v := range vecs {
		if len(v) != dim {
			t.Errorf("vector[%d] dimension %d != vector[0] dimension %d", i, len(v), dim)
		}
	}
	t.Logf("Embed: %d inputs → %d vectors of dimension %d (model=%s)",
		len(inputs), len(vecs), dim, embedModel)
}
