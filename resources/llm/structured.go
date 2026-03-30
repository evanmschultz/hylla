// Package llm provides embedded metadata for LLM capabilities.
package llm

import (
	"context"
	"embed"
	"encoding/json"
	"fmt"
	"strings"
)

// StructuredModel describes a model that supports structured JSON outputs.
type StructuredModel struct {
	// ProviderType is the provider registry type (openai|openrouter|openai-compat|anthropic|google).
	ProviderType string `json:"provider_type"`
	// ModelID is the provider model identifier, with optional '*' suffix for prefix matches.
	ModelID string `json:"model_id"`
	// Mode describes the structured output mechanism (json_schema|tools).
	Mode string `json:"mode"`
	// ContextWindow is the model's maximum prompt context size in tokens.
	ContextWindow int `json:"context_window"`
	// Notes capture source context for the entry.
	Notes string `json:"notes,omitempty"`
}

// StructuredModelAllowlist lists models approved for structured JSON output.
type StructuredModelAllowlist struct {
	// Models enumerates provider/model entries that are permitted.
	Models []StructuredModel `json:"models"`
}

// structuredModelsFS embeds the structured model allowlist.
//
//go:embed structured_models.json
var structuredModelsFS embed.FS

// LoadStructuredModelAllowlist returns the current structured-model allowlist from the shared metadata store.
func LoadStructuredModelAllowlist() (StructuredModelAllowlist, error) {
	return DefaultMetadataStore().LoadStructuredModelAllowlist(context.Background())
}

// LoadStructuredModelAllowlistFromJSON decodes and validates one structured model allowlist payload.
func LoadStructuredModelAllowlistFromJSON(raw []byte) (StructuredModelAllowlist, error) {
	var allowlist StructuredModelAllowlist
	if err := json.Unmarshal(raw, &allowlist); err != nil {
		return StructuredModelAllowlist{}, fmt.Errorf("decode structured models: %w", err)
	}
	if err := allowlist.Validate(); err != nil {
		return StructuredModelAllowlist{}, err
	}
	return allowlist, nil
}

// Validate verifies the structured model allowlist has the required fields.
func (a StructuredModelAllowlist) Validate() error {
	if len(a.Models) == 0 {
		return fmt.Errorf("structured model allowlist is empty")
	}
	for i, entry := range a.Models {
		if strings.TrimSpace(entry.ProviderType) == "" {
			return fmt.Errorf("structured model[%d] missing provider_type", i)
		}
		if strings.TrimSpace(entry.ModelID) == "" {
			return fmt.Errorf("structured model[%d] missing model_id", i)
		}
		if strings.TrimSpace(entry.Mode) == "" {
			return fmt.Errorf("structured model %q (provider_type %q) missing mode", entry.ModelID, entry.ProviderType)
		}
		if entry.ContextWindow <= 0 {
			return fmt.Errorf("structured model %q (provider_type %q) missing context_window", entry.ModelID, entry.ProviderType)
		}
	}
	return nil
}

// MatchStructuredModel finds the first allowlist entry that matches provider type and model ID.
func MatchStructuredModel(providerType, modelID string, allowlist StructuredModelAllowlist) (StructuredModel, bool) {
	providerType = strings.ToLower(strings.TrimSpace(providerType))
	modelID = strings.TrimSpace(modelID)
	if providerType == "" || modelID == "" {
		return StructuredModel{}, false
	}
	for _, entry := range allowlist.Models {
		if strings.ToLower(strings.TrimSpace(entry.ProviderType)) != providerType {
			continue
		}
		if modelMatches(entry.ModelID, modelID) {
			return entry, true
		}
	}
	return StructuredModel{}, false
}

// ContextWindowForStructuredModel returns the context window for a matched allowlist entry.
func ContextWindowForStructuredModel(providerType, modelID string, allowlist StructuredModelAllowlist) (int, bool) {
	entry, ok := MatchStructuredModel(providerType, modelID, allowlist)
	if !ok || entry.ContextWindow <= 0 {
		return 0, false
	}
	return entry.ContextWindow, true
}

// loadEmbeddedStructuredModelAllowlist loads and validates the embedded allowlist payload.
func loadEmbeddedStructuredModelAllowlist() (StructuredModelAllowlist, error) {
	raw, err := structuredModelsFS.ReadFile("structured_models.json")
	if err != nil {
		return StructuredModelAllowlist{}, fmt.Errorf("read structured models: %w", err)
	}
	return LoadStructuredModelAllowlistFromJSON(raw)
}

// modelMatches reports whether a model ID matches an allowlist pattern.
func modelMatches(pattern, modelID string) bool {
	pattern = strings.TrimSpace(pattern)
	if pattern == "" {
		return false
	}
	if pattern == "*" {
		return true
	}
	if strings.HasSuffix(pattern, "*") {
		return strings.HasPrefix(modelID, strings.TrimSuffix(pattern, "*"))
	}
	return pattern == modelID
}
