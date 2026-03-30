// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"fmt"
	"os"
	"sort"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/resources/llm"
)

type structuredModelAllowlistProvider interface {
	// StructuredModelAllowlist returns the current structured-model snapshot for a service.
	StructuredModelAllowlist() llm.StructuredModelAllowlist
}

// allowlistForService returns the structured-model snapshot exposed by a TUI service when available.
func allowlistForService(service Service) llm.StructuredModelAllowlist {
	if provider, ok := service.(structuredModelAllowlistProvider); ok {
		return provider.StructuredModelAllowlist()
	}
	return llm.StructuredModelAllowlist{}
}

// modelsForProvider returns the allowlisted models for a provider reference.
func modelsForProvider(config core.Config, providerRef string, allowlist llm.StructuredModelAllowlist) []string {
	provider, ok := config.Providers[providerRef]
	if !ok {
		return nil
	}
	providerType := strings.TrimSpace(provider.Type)
	if providerType == "" {
		return nil
	}
	seen := map[string]struct{}{}
	models := []string{}
	for _, entry := range allowlist.Models {
		if strings.TrimSpace(entry.ProviderType) != providerType {
			continue
		}
		if _, ok := seen[entry.ModelID]; ok {
			continue
		}
		seen[entry.ModelID] = struct{}{}
		models = append(models, entry.ModelID)
	}
	sort.Strings(models)
	return models
}

// ensureProviderAuth verifies a provider has any required API key set.
func ensureProviderAuth(config core.Config, providerRef string) error {
	providerRef = strings.TrimSpace(providerRef)
	if providerRef == "" {
		return fmt.Errorf("provider ref is empty")
	}
	provider, ok := config.Providers[providerRef]
	if !ok {
		return fmt.Errorf("provider %q is not configured", providerRef)
	}
	if provider.SkipAuth {
		return nil
	}
	envName := strings.TrimSpace(provider.APIKeyEnv)
	if envName == "" {
		return nil
	}
	if _, ok := os.LookupEnv(envName); ok {
		return nil
	}
	return fmt.Errorf("missing %s; add it in .hylla/.env or export it in your shell", envName)
}
