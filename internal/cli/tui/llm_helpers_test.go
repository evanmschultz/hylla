// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"os"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/resources/llm"
)

// TestModelsForProvider_Unknown verifies unknown providers return no models.
func TestModelsForProvider_Unknown(t *testing.T) {
	config := core.Config{Providers: map[string]core.ProviderConfig{}}
	if models := modelsForProvider(config, "missing", llm.StructuredModelAllowlist{}); len(models) != 0 {
		t.Fatalf("expected no models, got %d", len(models))
	}
}

// TestEnsureProviderAuth_Missing verifies missing env vars are detected.
func TestEnsureProviderAuth_Missing(t *testing.T) {
	envName := "HYLLA_TEST_API_KEY_MISSING"
	_ = os.Unsetenv(envName)
	config := core.Config{
		Providers: map[string]core.ProviderConfig{
			"test": {APIKeyEnv: envName, Type: "openai"},
		},
	}
	if err := ensureProviderAuth(config, "test"); err == nil {
		t.Fatalf("expected error for missing env")
	}
}

// TestEnsureProviderAuth_Skip verifies skip auth providers pass.
func TestEnsureProviderAuth_Skip(t *testing.T) {
	config := core.Config{
		Providers: map[string]core.ProviderConfig{
			"local": {SkipAuth: true},
		},
	}
	if err := ensureProviderAuth(config, "local"); err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
}
