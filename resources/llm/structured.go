// Package llm provides embedded metadata for LLM capabilities.
package llm

import (
	"embed"
	"encoding/json"
	"fmt"
	"strings"
	"sync"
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

var (
	allowlistOnce sync.Once
	allowlist     StructuredModelAllowlist
	allowlistErr  error
)

// LoadStructuredModelAllowlist loads the embedded structured model allowlist.
func LoadStructuredModelAllowlist() (StructuredModelAllowlist, error) {
	allowlistOnce.Do(func() {
		raw, err := structuredModelsFS.ReadFile("structured_models.json")
		if err != nil {
			allowlistErr = fmt.Errorf("read structured models: %w", err)
			return
		}
		if err := json.Unmarshal(raw, &allowlist); err != nil {
			allowlistErr = fmt.Errorf("decode structured models: %w", err)
			return
		}
		for _, entry := range allowlist.Models {
			if entry.ContextWindow <= 0 {
				allowlistErr = fmt.Errorf("structured model %q (provider_type %q) missing context_window", entry.ModelID, entry.ProviderType)
				return
			}
		}
	})
	if allowlistErr != nil {
		return StructuredModelAllowlist{}, allowlistErr
	}
	return allowlist, nil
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
