// Package cli provides tests for provider factory helpers.
package cli

import (
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestNormalizeProviderType verifies provider type normalization.
func TestNormalizeProviderType(t *testing.T) {
	t.Parallel()
	if normalizeProviderType("openaicompat") != providerTypeOpenAICompat {
		t.Fatalf("expected openai-compat normalization")
	}
	if normalizeProviderType("openai-compat") != providerTypeOpenAICompat {
		t.Fatalf("expected openai-compat normalization")
	}
}

// TestResolveGoogleBackend_VertexMissing verifies vertex validation.
func TestResolveGoogleBackend_VertexMissing(t *testing.T) {
	t.Parallel()
	_, err := resolveGoogleBackend(core.ProviderConfig{GoogleBackend: "vertex"})
	if err == nil {
		t.Fatalf("expected error when vertex fields missing")
	}
}

// TestResolveSummaryProviderRef_Error verifies provider ref validation.
func TestResolveSummaryProviderRef_Error(t *testing.T) {
	t.Parallel()
	config := core.DefaultConfig()
	config.Providers = core.ProviderRegistry{}
	if _, err := resolveSummaryProviderRef(inspectOptions{}, config); err == nil {
		t.Fatalf("expected summary provider_ref error")
	}
}

// TestResolveEmbeddingProviderRef_Error verifies embedding provider ref validation.
func TestResolveEmbeddingProviderRef_Error(t *testing.T) {
	t.Parallel()
	config := core.DefaultConfig()
	config.Providers = core.ProviderRegistry{}
	if _, err := resolveEmbeddingProviderRef(config); err == nil {
		t.Fatalf("expected embedding provider_ref error")
	}
}

// TestResolveObjectMode verifies object mode parsing.
func TestResolveObjectMode(t *testing.T) {
	t.Parallel()
	if _, err := resolveObjectMode("tool"); err != nil {
		t.Fatalf("resolve object mode: %v", err)
	}
	if _, err := resolveObjectMode("invalid"); err == nil {
		t.Fatalf("expected error for invalid object mode")
	}
}

// TestRequireAPIKeyWithEnv verifies API key resolution.
func TestRequireAPIKeyWithEnv(t *testing.T) {
	t.Setenv("TEST_API_KEY", "value")
	key, err := requireAPIKeyWithEnv("TEST_API_KEY", "", true)
	if err != nil {
		t.Fatalf("require key: %v", err)
	}
	if key != "value" {
		t.Fatalf("expected key value, got %q", key)
	}
}

// TestParseFantasyProviderOptions_Empty verifies empty options behavior.
func TestParseFantasyProviderOptions_Empty(t *testing.T) {
	t.Parallel()
	opts, err := parseFantasyProviderOptions(providerTypeOpenAI, false, nil)
	if err != nil {
		t.Fatalf("parse options: %v", err)
	}
	if opts != nil {
		t.Fatalf("expected nil options")
	}
}

// TestBuildRegistryProvider_FantasyOpenAICompat verifies fantasy provider building.
func TestBuildRegistryProvider_FantasyOpenAICompat(t *testing.T) {
	t.Parallel()
	config := core.DefaultConfig()
	config.Providers = core.ProviderRegistry{
		"compat": {
			Driver:  providerDriverFantasy,
			Type:    providerTypeOpenAICompat,
			BaseURL: "https://example.com/v1",
		},
	}
	factory := newProviderFactory(&stubLogger{}, config)
	port, meta, err := factory.buildRegistryProvider("compat", false)
	if err != nil {
		t.Fatalf("build provider: %v", err)
	}
	if port == nil {
		t.Fatalf("expected provider port")
	}
	if meta.Provider != providerTypeOpenAICompat {
		t.Fatalf("expected provider type openai-compat, got %q", meta.Provider)
	}
}

// TestNormalizeProviderDriver verifies driver normalization.
func TestNormalizeProviderDriver(t *testing.T) {
	t.Parallel()
	if normalizeProviderDriver("Fantasy") != providerDriverFantasy {
		t.Fatalf("expected fantasy normalization")
	}
}

// TestShouldForceTextSummaryObjectMode_Ollama verifies Ollama summary providers are forced to text mode.
func TestShouldForceTextSummaryObjectMode_Ollama(t *testing.T) {
	t.Parallel()
	cfg := core.ProviderConfig{
		BaseURL:    "http://localhost:11434/v1",
		ObjectMode: "tool",
	}
	if !shouldForceTextSummaryObjectMode("ollama", providerTypeOpenAICompat, cfg) {
		t.Fatalf("expected ollama summary provider to force text mode")
	}
}

// TestShouldForceTextSummaryObjectMode_NonOllama verifies non-Ollama providers keep their configured mode.
func TestShouldForceTextSummaryObjectMode_NonOllama(t *testing.T) {
	t.Parallel()
	cfg := core.ProviderConfig{
		BaseURL:    "https://api.together.xyz/v1",
		ObjectMode: "tool",
	}
	if shouldForceTextSummaryObjectMode("together", providerTypeOpenAICompat, cfg) {
		t.Fatalf("did not expect together summary provider to force text mode")
	}
}

// TestNormalizeSummaryProviderConfig_OllamaForcesText verifies Ollama summary config normalization swaps tool mode for text.
func TestNormalizeSummaryProviderConfig_OllamaForcesText(t *testing.T) {
	t.Parallel()
	cfg := core.ProviderConfig{
		BaseURL:    "http://localhost:11434/v1",
		ObjectMode: "tool",
	}
	normalized := normalizeSummaryProviderConfig("ollama", providerTypeOpenAICompat, cfg, nil)
	if normalized.ObjectMode != "text" {
		t.Fatalf("object_mode = %q, want text", normalized.ObjectMode)
	}
}
