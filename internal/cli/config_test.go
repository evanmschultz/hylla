// Package cli provides tests for config resolution precedence.
package cli

import (
	"os"
	"path/filepath"
	"testing"
)

// TestResolveConfig_Precedence verifies CLI > env > toml > defaults precedence.
func TestResolveConfig_Precedence(t *testing.T) {
	t.Setenv("HYLLA_DGRAPH_ADDR", "env:9080")
	t.Setenv("HYLLA_LOG_LEVEL", "debug")
	t.Setenv("HYLLA_SUMMARY_PROVIDER", "openai")
	t.Setenv(openAISummaryModelEnv, "env-summary")
	t.Setenv(openAIEmbeddingModelEnv, "env-embed")

	dir := t.TempDir()
	configPath := filepath.Join(dir, "hylla.toml")
	configBody := `
[dgraph]
addr = "toml:9080"

[cli]
log_level = "info"

[enrichment]
provider = "anthropic"
model = "toml-summary"

[embedding]
model = "toml-embed"
`
	if err := os.WriteFile(configPath, []byte(configBody), 0o600); err != nil {
		t.Fatalf("write config: %v", err)
	}

	options := GlobalOptions{
		ConfigPath: configPath,
		LogLevel:   "warn",
		DgraphAddr: "cli:9080",
	}

	config, err := ResolveConfig(options)
	if err != nil {
		t.Fatalf("resolve config: %v", err)
	}

	if config.Dgraph.Addr != "cli:9080" {
		t.Fatalf("expected CLI dgraph addr, got %q", config.Dgraph.Addr)
	}
	if config.CLI.LogLevel != "warn" {
		t.Fatalf("expected CLI log level, got %q", config.CLI.LogLevel)
	}
	if config.Enrichment.Provider != "openai" {
		t.Fatalf("expected env summary provider, got %q", config.Enrichment.Provider)
	}
	if config.Enrichment.Model != "env-summary" {
		t.Fatalf("expected env summary model, got %q", config.Enrichment.Model)
	}
	if config.Embedding.Model != "env-embed" {
		t.Fatalf("expected env embed model, got %q", config.Embedding.Model)
	}
}
