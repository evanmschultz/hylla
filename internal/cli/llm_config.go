// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"fmt"
	"os"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
)

// llmProviderSummary captures resolved provider details for reporting.
type llmProviderSummary struct {
	// Ref is the provider_ref configured for summaries/embeddings.
	Ref string
	// Type is the provider type (openai|openai-compat|openrouter|anthropic|google).
	Type string
	// Model is the configured model identifier.
	Model string
	// ObjectMode is the configured structured output mode.
	ObjectMode string
	// APIKeyEnv is the configured API key environment variable name.
	APIKeyEnv string
	// BaseURL is the configured base URL override.
	BaseURL string
}

// buildLLMConfigReport builds a human-readable summary of the LLM config.
func buildLLMConfigReport(config core.Config) (string, error) {
	summaryRef := strings.TrimSpace(config.Enrichment.ProviderRef)
	if summaryRef == "" {
		return "", fmt.Errorf("enrichment.provider_ref is required")
	}
	summaryModel := strings.TrimSpace(config.Enrichment.Model)
	if summaryModel == "" {
		return "", fmt.Errorf("enrichment.model is required")
	}
	embedRef := strings.TrimSpace(config.Embedding.ProviderRef)
	if embedRef == "" {
		return "", fmt.Errorf("embedding.provider_ref is required")
	}
	embedModel := strings.TrimSpace(config.Embedding.Model)
	if embedModel == "" {
		return "", fmt.Errorf("embedding.model is required")
	}

	summaryProvider, err := providerSummaryForRef(config, summaryRef, summaryModel)
	if err != nil {
		return "", err
	}
	embeddingProvider, err := providerSummaryForRef(config, embedRef, embedModel)
	if err != nil {
		return "", err
	}

	var builder strings.Builder
	builder.WriteString("LLM config (resolved)\n")
	writeProviderSummary(&builder, "Summary", summaryProvider)
	writeProviderSummary(&builder, "Embedding", embeddingProvider)
	return builder.String(), nil
}

// providerSummaryForRef resolves provider details for a registry ref.
func providerSummaryForRef(config core.Config, ref string, model string) (llmProviderSummary, error) {
	cfg, ok := config.Providers[ref]
	if !ok {
		return llmProviderSummary{}, fmt.Errorf("provider_ref %q not found in providers registry", ref)
	}
	return llmProviderSummary{
		Ref:        ref,
		Type:       strings.TrimSpace(cfg.Type),
		Model:      model,
		ObjectMode: strings.TrimSpace(cfg.ObjectMode),
		APIKeyEnv:  strings.TrimSpace(cfg.APIKeyEnv),
		BaseURL:    strings.TrimSpace(cfg.BaseURL),
	}, nil
}

// writeProviderSummary writes formatted provider details into a builder.
func writeProviderSummary(builder *strings.Builder, label string, summary llmProviderSummary) {
	if builder == nil {
		return
	}
	fmt.Fprintf(builder, "%s:\n", label)
	fmt.Fprintf(builder, "  provider_ref: %s\n", summary.Ref)
	fmt.Fprintf(builder, "  provider_type: %s\n", emptyFallback(summary.Type, "(default)"))
	fmt.Fprintf(builder, "  model: %s\n", summary.Model)
	fmt.Fprintf(builder, "  object_mode: %s\n", emptyFallback(summary.ObjectMode, "(default)"))
	fmt.Fprintf(builder, "  api_key_env: %s\n", emptyFallback(summary.APIKeyEnv, "(none)"))
	if summary.BaseURL != "" {
		fmt.Fprintf(builder, "  base_url: %s\n", summary.BaseURL)
	}
}

// emptyFallback returns a fallback string when value is empty.
func emptyFallback(value, fallback string) string {
	if strings.TrimSpace(value) == "" {
		return fallback
	}
	return value
}

// runLLMConfig prints the resolved LLM config for summaries/embeddings.
func (r *Runner) runLLMConfig(_ context.Context) error {
	if r == nil {
		return fmt.Errorf("runner is nil")
	}
	report, err := buildLLMConfigReport(r.config)
	if err != nil {
		return err
	}
	if _, err := fmt.Fprint(os.Stdout, report); err != nil {
		return fmt.Errorf("write llm config: %w", err)
	}
	return nil
}
