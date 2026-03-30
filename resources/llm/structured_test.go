// Package llm provides tests for structured model allowlist helpers.
package llm

import (
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/BurntSushi/toml"
)

// TestLoadStructuredModelAllowlist verifies the embedded allowlist loads.
func TestLoadStructuredModelAllowlist(t *testing.T) {
	allowlist, err := LoadStructuredModelAllowlist()
	if err != nil {
		t.Fatalf("load allowlist: %v", err)
	}
	if len(allowlist.Models) == 0 {
		t.Fatalf("expected structured model allowlist to have entries")
	}
	allowed := false
	contextWindow := 0
	for _, entry := range allowlist.Models {
		if entry.ProviderType == "openai" && entry.ModelID == "gpt-4o-mini-2024-07-18" {
			allowed = true
			contextWindow = entry.ContextWindow
			break
		}
	}
	if !allowed {
		t.Fatalf("expected openai gpt-4o-mini-2024-07-18 to be allowlisted")
	}
	if contextWindow <= 0 {
		t.Fatalf("expected allowlisted model to include context_window")
	}
}

// TestLoadStructuredModelAllowlist_IncludesOllamaLocalAndCloudTags verifies representative documented Ollama tags are allowlisted with their exact published names.
func TestLoadStructuredModelAllowlist_IncludesOllamaLocalAndCloudTags(t *testing.T) {
	t.Parallel()
	allowlist, err := LoadStructuredModelAllowlist()
	if err != nil {
		t.Fatalf("load allowlist: %v", err)
	}

	cases := []struct {
		name         string
		providerType string
		modelID      string
		wantCloudTag bool
	}{
		{name: "qwen3-local", providerType: "openai-compat", modelID: "qwen3:30b"},
		{name: "qwen3-coder-local", providerType: "openai-compat", modelID: "qwen3-coder:480b"},
		{name: "gpt-oss-local", providerType: "openai-compat", modelID: "gpt-oss:120b"},
		{name: "gemma3-local", providerType: "openai-compat", modelID: "gemma3:27b"},
		{name: "devstral-small-2-local", providerType: "openai-compat", modelID: "devstral-small-2:24b"},
		{name: "glm-4.7-flash-local", providerType: "openai-compat", modelID: "glm-4.7-flash"},
		{name: "kimi-k2.5-cloud", providerType: "openai-compat", modelID: "kimi-k2.5:cloud", wantCloudTag: true},
		{name: "qwen3-coder-cloud", providerType: "openai-compat", modelID: "qwen3-coder:480b-cloud", wantCloudTag: true},
		{name: "gpt-oss-cloud", providerType: "openai-compat", modelID: "gpt-oss:120b-cloud", wantCloudTag: true},
		{name: "gemma3-cloud", providerType: "openai-compat", modelID: "gemma3:27b-cloud", wantCloudTag: true},
		{name: "devstral-small-2-cloud", providerType: "openai-compat", modelID: "devstral-small-2:24b-cloud", wantCloudTag: true},
		{name: "glm-4.7-cloud", providerType: "openai-compat", modelID: "glm-4.7:cloud", wantCloudTag: true},
		{name: "qwen3-vl-cloud", providerType: "openai-compat", modelID: "qwen3-vl:235b-cloud", wantCloudTag: true},
	}

	for _, tc := range cases {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			entry, ok := MatchStructuredModel(tc.providerType, tc.modelID, allowlist)
			if !ok {
				t.Fatalf("expected %s %q to be allowlisted", tc.providerType, tc.modelID)
			}
			if entry.ContextWindow <= 0 {
				t.Fatalf("expected %s %q to include context_window", tc.providerType, tc.modelID)
			}
			hasCloudSuffix := strings.HasSuffix(tc.modelID, ":cloud") || strings.HasSuffix(tc.modelID, "-cloud")
			if tc.wantCloudTag && !hasCloudSuffix {
				t.Fatalf("expected cloud tag %q to preserve its published cloud suffix", tc.modelID)
			}
			if !tc.wantCloudTag && hasCloudSuffix {
				t.Fatalf("expected local tag %q to omit cloud suffix", tc.modelID)
			}
		})
	}
}

// TestLoadStructuredModelAllowlist_IncludesDocumentedSummaryDefaults verifies the example config defaults remain allowlisted and also checks the local config when present.
func TestLoadStructuredModelAllowlist_IncludesDocumentedSummaryDefaults(t *testing.T) {
	t.Parallel()
	allowlist, err := LoadStructuredModelAllowlist()
	if err != nil {
		t.Fatalf("load allowlist: %v", err)
	}

	paths := []string{filepath.Join("..", "..", ".hylla", "config.example.toml")}
	localConfigPath := filepath.Join("..", "..", ".hylla", "config.toml")
	if _, err := os.Stat(localConfigPath); err == nil {
		paths = append(paths, localConfigPath)
	} else if !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("stat %s: %v", localConfigPath, err)
	}

	for _, path := range paths {
		config := loadStructuredModelTestConfig(t, path)
		providerType := providerTypeForStructuredModelTest(t, config.Enrichment.ProviderRef, config.Providers)
		if _, ok := MatchStructuredModel(providerType, config.Enrichment.Model, allowlist); !ok {
			t.Fatalf("expected %s enrichment model %q (provider_type %q) to be allowlisted", path, config.Enrichment.Model, providerType)
		}
	}
}

// TestStructuredModelAllowlist_Validate verifies a minimal allowlist validates.
func TestStructuredModelAllowlist_Validate(t *testing.T) {
	t.Parallel()
	allowlist := StructuredModelAllowlist{
		Models: []StructuredModel{
			{
				ProviderType:  "openai",
				ModelID:       "gpt-4o",
				Mode:          "json_schema",
				ContextWindow: 128000,
			},
		},
	}
	if err := allowlist.Validate(); err != nil {
		t.Fatalf("validate allowlist: %v", err)
	}
}

// TestMatchStructuredModel_Exact verifies exact model ID matching.
func TestMatchStructuredModel_Exact(t *testing.T) {
	allowlist := StructuredModelAllowlist{
		Models: []StructuredModel{
			{ProviderType: "openai", ModelID: "gpt-4o-mini-2024-07-18"},
		},
	}
	if _, ok := MatchStructuredModel("openai", "gpt-4o-mini-2024-07-18", allowlist); !ok {
		t.Fatalf("expected exact model match to succeed")
	}
	if _, ok := MatchStructuredModel("openai", "gpt-4o-mini", allowlist); ok {
		t.Fatalf("expected exact model match to fail for other model")
	}
}

// TestMatchStructuredModel_Prefix verifies wildcard prefix matching.
func TestMatchStructuredModel_Prefix(t *testing.T) {
	allowlist := StructuredModelAllowlist{
		Models: []StructuredModel{
			{ProviderType: "openrouter", ModelID: "openai/gpt-4o*"},
		},
	}
	if _, ok := MatchStructuredModel("openrouter", "openai/gpt-4o-2024-08-06", allowlist); !ok {
		t.Fatalf("expected prefix match to succeed")
	}
	if _, ok := MatchStructuredModel("openrouter", "openai/gpt-3.5-turbo", allowlist); ok {
		t.Fatalf("expected prefix match to fail for other model")
	}
}

// TestMatchStructuredModel_Errors verifies empty inputs do not match.
func TestMatchStructuredModel_Errors(t *testing.T) {
	allowlist := StructuredModelAllowlist{
		Models: []StructuredModel{
			{ProviderType: "openai", ModelID: "*"},
		},
	}
	if _, ok := MatchStructuredModel("", "gpt-4o", allowlist); ok {
		t.Fatalf("expected empty provider type to fail")
	}
	if _, ok := MatchStructuredModel("openai", "", allowlist); ok {
		t.Fatalf("expected empty model id to fail")
	}
	if _, ok := MatchStructuredModel("openai", "gpt-4o", allowlist); !ok {
		t.Fatalf("expected wildcard model to match")
	}
}

type structuredModelTestConfig struct {
	Enrichment struct {
		Model       string `toml:"model"`
		ProviderRef string `toml:"provider_ref"`
	} `toml:"enrichment"`
	Providers structuredModelProviders `toml:"providers"`
}

// loadStructuredModelTestConfig decodes a Hylla TOML config for allowlist parity assertions.
func loadStructuredModelTestConfig(t *testing.T, path string) structuredModelTestConfig {
	t.Helper()
	var config structuredModelTestConfig
	if _, err := toml.DecodeFile(path, &config); err != nil {
		t.Fatalf("decode %s: %v", path, err)
	}
	return config
}

// providerTypeForStructuredModelTest resolves the configured provider reference to its structured-output provider type.
func providerTypeForStructuredModelTest(t *testing.T, providerRef string, providers structuredModelProviders) string {
	t.Helper()
	switch providerRef {
	case "ollama":
		return providers.Ollama.Type
	case "together":
		return providers.Together.Type
	case "openai":
		return providers.OpenAI.Type
	case "openrouter":
		return providers.OpenRouter.Type
	case "anthropic":
		return providers.Anthropic.Type
	case "google":
		return providers.Google.Type
	default:
		t.Fatalf("unsupported provider_ref %q in structured model config parity test", providerRef)
		return ""
	}
}

type structuredModelProviders struct {
	Ollama struct {
		Type string `toml:"type"`
	} `toml:"ollama"`
	Together struct {
		Type string `toml:"type"`
	} `toml:"together"`
	OpenAI struct {
		Type string `toml:"type"`
	} `toml:"openai"`
	OpenRouter struct {
		Type string `toml:"type"`
	} `toml:"openrouter"`
	Anthropic struct {
		Type string `toml:"type"`
	} `toml:"anthropic"`
	Google struct {
		Type string `toml:"type"`
	} `toml:"google"`
}
