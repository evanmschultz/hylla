// Package cli wires CLI commands to application services.
package cli

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"

	"github.com/BurntSushi/toml"
	"github.com/evanmschultz/hylla/internal/core"
)

const (
	// configPathEnv is the environment variable for config path overrides.
	configPathEnv = "HYLLA_CONFIG"
	// logLevelEnv overrides the CLI log level.
	logLevelEnv = "HYLLA_LOG_LEVEL"
	// summaryProviderEnv overrides the summary provider selection.
	summaryProviderEnv = "HYLLA_SUMMARY_PROVIDER"
)

// ResolveConfig loads configuration using CLI flags, environment, and TOML files.
func ResolveConfig(options GlobalOptions) (core.Config, error) {
	config := core.DefaultConfig()
	fileConfig, err := loadConfigFile(options.ConfigPath)
	if err != nil {
		return core.Config{}, err
	}
	config = mergeConfig(config, fileConfig)
	config = applyEnvOverrides(config)
	config = applyGlobalOverrides(config, options)
	return config, nil
}

// loadConfigFile loads TOML config from a path or default locations.
func loadConfigFile(path string) (core.Config, error) {
	overrides := core.Config{}
	path = strings.TrimSpace(path)
	if path == "" {
		if envPath := strings.TrimSpace(os.Getenv(configPathEnv)); envPath != "" {
			path = envPath
		}
	}
	if path == "" {
		if fileExists("hylla.toml") {
			path = "hylla.toml"
		}
	}
	if path == "" {
		return overrides, nil
	}
	abs, err := filepath.Abs(path)
	if err != nil {
		return core.Config{}, fmt.Errorf("resolve config path: %w", err)
	}
	if _, err := os.Stat(abs); err != nil {
		return core.Config{}, fmt.Errorf("read config file: %w", err)
	}
	if _, err := toml.DecodeFile(abs, &overrides); err != nil {
		return core.Config{}, fmt.Errorf("decode config file: %w", err)
	}
	return overrides, nil
}

// mergeConfig overlays non-zero values from overrides onto base.
func mergeConfig(base core.Config, overrides core.Config) core.Config {
	if overrides.Dgraph.Addr != "" {
		base.Dgraph.Addr = overrides.Dgraph.Addr
	}
	if overrides.CLI.LogLevel != "" {
		base.CLI.LogLevel = overrides.CLI.LogLevel
	}
	base.Enrichment = mergeEnrichment(base.Enrichment, overrides.Enrichment)
	base.Embedding = mergeEmbedding(base.Embedding, overrides.Embedding)
	if overrides.LSP.Timeout != 0 {
		base.LSP.Timeout = overrides.LSP.Timeout
	}
	if overrides.Ingest.MaxFiles != 0 {
		base.Ingest.MaxFiles = overrides.Ingest.MaxFiles
	}
	return base
}

// mergeEnrichment merges enrichment config overrides.
func mergeEnrichment(base core.EnrichmentConfig, overrides core.EnrichmentConfig) core.EnrichmentConfig {
	if overrides.Provider != "" {
		base.Provider = overrides.Provider
	}
	if overrides.Interface != "" {
		base.Interface = overrides.Interface
	}
	if overrides.Model != "" {
		base.Model = overrides.Model
	}
	if overrides.Version != "" {
		base.Version = overrides.Version
	}
	if overrides.MaxTokens != 0 {
		base.MaxTokens = overrides.MaxTokens
	}
	if overrides.Temperature != 0 {
		base.Temperature = overrides.Temperature
	}
	if overrides.Timeout != 0 {
		base.Timeout = overrides.Timeout
	}
	if overrides.RetryMax != 0 {
		base.RetryMax = overrides.RetryMax
	}
	if overrides.BudgetCalls != 0 {
		base.BudgetCalls = overrides.BudgetCalls
	}
	if overrides.BaseURL != "" {
		base.BaseURL = overrides.BaseURL
	}
	if len(overrides.Headers) > 0 {
		base.Headers = overrides.Headers
	}
	if len(overrides.ExtraBody) > 0 {
		base.ExtraBody = overrides.ExtraBody
	}
	return base
}

// mergeEmbedding merges embedding config overrides.
func mergeEmbedding(base core.EmbeddingConfig, overrides core.EmbeddingConfig) core.EmbeddingConfig {
	if overrides.Provider != "" {
		base.Provider = overrides.Provider
	}
	if overrides.Interface != "" {
		base.Interface = overrides.Interface
	}
	if overrides.Model != "" {
		base.Model = overrides.Model
	}
	if overrides.Dimensions != 0 {
		base.Dimensions = overrides.Dimensions
	}
	if overrides.Timeout != 0 {
		base.Timeout = overrides.Timeout
	}
	if overrides.RetryMax != 0 {
		base.RetryMax = overrides.RetryMax
	}
	if overrides.BudgetCalls != 0 {
		base.BudgetCalls = overrides.BudgetCalls
	}
	if overrides.BudgetInputs != 0 {
		base.BudgetInputs = overrides.BudgetInputs
	}
	if overrides.BaseURL != "" {
		base.BaseURL = overrides.BaseURL
	}
	if len(overrides.Headers) > 0 {
		base.Headers = overrides.Headers
	}
	if len(overrides.ExtraBody) > 0 {
		base.ExtraBody = overrides.ExtraBody
	}
	return base
}

// applyEnvOverrides applies environment variable overrides to config.
func applyEnvOverrides(config core.Config) core.Config {
	if value := strings.TrimSpace(os.Getenv("HYLLA_DGRAPH_ADDR")); value != "" {
		config.Dgraph.Addr = value
	}
	if value := strings.TrimSpace(os.Getenv(logLevelEnv)); value != "" {
		config.CLI.LogLevel = value
	}
	if value := strings.TrimSpace(os.Getenv(summaryProviderEnv)); value != "" {
		config.Enrichment.Provider = value
	}
	if value := strings.TrimSpace(os.Getenv(openAISummaryModelEnv)); value != "" {
		if strings.EqualFold(config.Enrichment.Provider, "openai") || config.Enrichment.Provider == "" {
			config.Enrichment.Model = value
		}
	}
	if value := strings.TrimSpace(os.Getenv(anthropicSummaryModelEnv)); value != "" {
		if strings.EqualFold(config.Enrichment.Provider, "anthropic") {
			config.Enrichment.Model = value
		}
	}
	if value := strings.TrimSpace(os.Getenv(openAIEmbeddingModelEnv)); value != "" {
		config.Embedding.Model = value
	}
	return config
}

// applyGlobalOverrides applies CLI global flags as the highest-precedence overrides.
func applyGlobalOverrides(config core.Config, options GlobalOptions) core.Config {
	if strings.TrimSpace(options.DgraphAddr) != "" {
		config.Dgraph.Addr = strings.TrimSpace(options.DgraphAddr)
	}
	if strings.TrimSpace(options.LogLevel) != "" {
		config.CLI.LogLevel = strings.TrimSpace(options.LogLevel)
	}
	return config
}
