// Package core holds language-agnostic domain types shared across services.
package core

import "time"

// Config captures runtime configuration resolved from files, env, and CLI flags.
type Config struct {
	Dgraph     DgraphConfig     `toml:"dgraph"`
	CLI        CLIConfig        `toml:"cli"`
	Enrichment EnrichmentConfig `toml:"enrichment"`
	Embedding  EmbeddingConfig  `toml:"embedding"`
	LSP        LSPConfig        `toml:"lsp"`
	Ingest     IngestConfig     `toml:"ingest"`
}

// DgraphConfig configures the Dgraph connection.
type DgraphConfig struct {
	Addr string `toml:"addr"`
}

// CLIConfig configures CLI defaults.
type CLIConfig struct {
	LogLevel string `toml:"log_level"`
}

// EnrichmentConfig configures summary generation.
type EnrichmentConfig struct {
	Provider    string            `toml:"provider"`
	Interface   string            `toml:"interface"`
	Model       string            `toml:"model"`
	Version     string            `toml:"version"`
	MaxTokens   int               `toml:"max_tokens"`
	Temperature float64           `toml:"temperature"`
	Timeout     time.Duration     `toml:"timeout"`
	RetryMax    int               `toml:"retry_max"`
	BudgetCalls int               `toml:"budget_calls"`
	BaseURL     string            `toml:"base_url"`
	Headers     map[string]string `toml:"headers"`
	ExtraBody   map[string]any    `toml:"extra_body"`
}

// EmbeddingConfig configures embedding generation.
type EmbeddingConfig struct {
	Provider     string            `toml:"provider"`
	Interface    string            `toml:"interface"`
	Model        string            `toml:"model"`
	Dimensions   int               `toml:"dimensions"`
	Timeout      time.Duration     `toml:"timeout"`
	RetryMax     int               `toml:"retry_max"`
	BudgetCalls  int               `toml:"budget_calls"`
	BudgetInputs int               `toml:"budget_inputs"`
	BaseURL      string            `toml:"base_url"`
	Headers      map[string]string `toml:"headers"`
	ExtraBody    map[string]any    `toml:"extra_body"`
}

// LSPConfig configures language server settings.
type LSPConfig struct {
	Timeout time.Duration `toml:"timeout"`
}

// IngestConfig configures ingest orchestration.
type IngestConfig struct {
	MaxFiles int `toml:"max_files"`
}

// DefaultConfig returns the baseline configuration values.
func DefaultConfig() Config {
	return Config{
		Dgraph: DgraphConfig{
			Addr: "localhost:9080",
		},
		CLI: CLIConfig{
			LogLevel: "",
		},
		Enrichment: EnrichmentConfig{
			Provider:    "openai",
			Interface:   "api",
			Model:       "gpt-4o-mini",
			MaxTokens:   256,
			Temperature: 0.2,
			Timeout:     30 * time.Second,
			RetryMax:    2,
			BudgetCalls: 200,
		},
		Embedding: EmbeddingConfig{
			Provider:     "openai",
			Interface:    "api",
			Model:        "text-embedding-3-small",
			Dimensions:   1536,
			Timeout:      30 * time.Second,
			RetryMax:     2,
			BudgetCalls:  1000,
			BudgetInputs: 20000,
		},
		LSP: LSPConfig{
			Timeout: 30 * time.Second,
		},
		Ingest: IngestConfig{
			MaxFiles: 0,
		},
	}
}
