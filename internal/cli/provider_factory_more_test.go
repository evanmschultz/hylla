// Package cli provides additional tests for provider factory behavior.
package cli

import (
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestBuildSummaryProvider_RegistryOpenAI verifies registry summary provider selection.
func TestBuildSummaryProvider_RegistryOpenAI(t *testing.T) {
	t.Setenv(openAIKeyEnv, "test-key")
	config := core.DefaultConfig()
	config.Providers = core.ProviderRegistry{
		"openai": {
			Driver:          providerDriverFantasy,
			Type:            providerTypeOpenAI,
			Organization:    "org",
			Project:         "proj",
			UseResponsesAPI: true,
			Headers:         map[string]string{"X-Test": "1"},
			ProviderOptions: map[string]any{"user": "hylla"},
			ObjectMode:      "json",
		},
	}
	factory := newProviderFactory(&stubLogger{}, config)
	port, meta, err := factory.buildSummaryProvider("openai")
	if err != nil {
		t.Fatalf("build summary provider: %v", err)
	}
	if port == nil {
		t.Fatalf("expected provider port")
	}
	if meta.Interface != providerDriverFantasy {
		t.Fatalf("expected fantasy interface, got %q", meta.Interface)
	}
}

// TestBuildEmbeddingProvider_RegistryOpenAI verifies registry embedding selection.
func TestBuildEmbeddingProvider_RegistryOpenAI(t *testing.T) {
	t.Setenv(openAIKeyEnv, "test-key")
	config := core.DefaultConfig()
	config.Providers = core.ProviderRegistry{
		"openai": {Driver: providerDriverFantasy, Type: providerTypeOpenAI, APIKeyEnv: openAIKeyEnv},
	}
	factory := newProviderFactory(&stubLogger{}, config)
	port, err := factory.buildEmbeddingProvider("openai")
	if err != nil {
		t.Fatalf("build embedding provider: %v", err)
	}
	if port == nil {
		t.Fatalf("expected embedding provider")
	}
}

// TestBuildRegistryProvider_Errors verifies registry validation errors.
func TestBuildRegistryProvider_Errors(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name   string
		ref    string
		config core.Config
	}{
		{
			name:   "empty-ref",
			ref:    "",
			config: core.Config{Providers: core.ProviderRegistry{"x": {Type: providerTypeOpenAI}}},
		},
		{
			name:   "missing-ref",
			ref:    "missing",
			config: core.Config{Providers: core.ProviderRegistry{}},
		},
		{
			name:   "missing-type",
			ref:    "bad",
			config: core.Config{Providers: core.ProviderRegistry{"bad": {Driver: providerDriverFantasy}}},
		},
		{
			name:   "unsupported-driver",
			ref:    "bad",
			config: core.Config{Providers: core.ProviderRegistry{"bad": {Driver: "sdk", Type: providerTypeOpenAI}}},
		},
	}
	for _, testCase := range cases {
		factory := newProviderFactory(&stubLogger{}, testCase.config)
		if _, _, err := factory.buildRegistryProvider(testCase.ref, false); err == nil {
			t.Fatalf("expected error for case %s", testCase.name)
		}
	}
}

// TestBuildRegistryProvider_DefaultDriver verifies fantasy is the implicit driver.
func TestBuildRegistryProvider_DefaultDriver(t *testing.T) {
	t.Setenv(openAIKeyEnv, "test-key")
	config := core.DefaultConfig()
	config.Providers = core.ProviderRegistry{
		"openai": {Type: providerTypeOpenAI, APIKeyEnv: openAIKeyEnv},
	}
	factory := newProviderFactory(&stubLogger{}, config)
	port, meta, err := factory.buildRegistryProvider("openai", false)
	if err != nil {
		t.Fatalf("build provider: %v", err)
	}
	if port == nil {
		t.Fatalf("expected provider port")
	}
	if meta.Interface != providerDriverFantasy {
		t.Fatalf("expected fantasy interface, got %q", meta.Interface)
	}
}

// TestBuildFantasyProvider_OpenRouter verifies OpenRouter fantasy provider creation.
func TestBuildFantasyProvider_OpenRouter(t *testing.T) {
	t.Setenv(openRouterKeyEnv, "test-key")
	config := core.DefaultConfig()
	config.Providers = core.ProviderRegistry{
		"router": {
			Driver:          providerDriverFantasy,
			Type:            providerTypeOpenRouter,
			ObjectMode:      "tool",
			Headers:         map[string]string{"X-Test": "1"},
			ProviderOptions: map[string]any{"user": "hylla"},
		},
	}
	factory := newProviderFactory(&stubLogger{}, config)
	port, meta, err := factory.buildRegistryProvider("router", false)
	if err != nil {
		t.Fatalf("build openrouter provider: %v", err)
	}
	if port == nil {
		t.Fatalf("expected openrouter provider")
	}
	if meta.Provider != providerTypeOpenRouter {
		t.Fatalf("expected provider openrouter, got %q", meta.Provider)
	}
}

// TestBuildFantasyProvider_AnthropicEmbeddingUnsupported verifies embedding rejection.
func TestBuildFantasyProvider_AnthropicEmbeddingUnsupported(t *testing.T) {
	t.Setenv(anthropicKeyEnv, "test-key")
	config := core.DefaultConfig()
	config.Providers = core.ProviderRegistry{
		"anthropic": {Driver: providerDriverFantasy, Type: providerTypeAnthropic},
	}
	factory := newProviderFactory(&stubLogger{}, config)
	if _, _, err := factory.buildRegistryProvider("anthropic", true); err == nil {
		t.Fatalf("expected embedding unsupported error")
	}
}

// TestBuildFantasyProvider_GoogleVertex verifies Google vertex configuration.
func TestBuildFantasyProvider_GoogleVertex(t *testing.T) {
	t.Parallel()
	config := core.DefaultConfig()
	config.Providers = core.ProviderRegistry{
		"google": {
			Driver:         providerDriverFantasy,
			Type:           providerTypeGoogle,
			GoogleBackend:  "vertex",
			GoogleProject:  "proj",
			GoogleLocation: "loc",
			ObjectMode:     "text",
		},
	}
	factory := newProviderFactory(&stubLogger{}, config)
	port, meta, err := factory.buildRegistryProvider("google", false)
	if err != nil {
		t.Fatalf("build google provider: %v", err)
	}
	if port == nil {
		t.Fatalf("expected google provider")
	}
	if meta.Provider != providerTypeGoogle {
		t.Fatalf("expected provider google, got %q", meta.Provider)
	}
}

// TestBuildFantasyProvider_OpenRouterBaseURLError verifies openrouter base url validation.
func TestBuildFantasyProvider_OpenRouterBaseURLError(t *testing.T) {
	t.Parallel()
	config := core.DefaultConfig()
	config.Providers = core.ProviderRegistry{
		"router": {Driver: providerDriverFantasy, Type: providerTypeOpenRouter, BaseURL: "https://example.com"},
	}
	factory := newProviderFactory(&stubLogger{}, config)
	if _, _, err := factory.buildRegistryProvider("router", false); err == nil {
		t.Fatalf("expected base_url error for openrouter")
	}
}

// TestResolveSummaryProviderRef_Override verifies registry overrides.
func TestResolveSummaryProviderRef_Override(t *testing.T) {
	t.Parallel()
	config := core.DefaultConfig()
	config.Providers = core.ProviderRegistry{
		"primary": {Driver: providerDriverFantasy, Type: providerTypeOpenAI},
	}
	ref, err := resolveSummaryProviderRef(inspectOptions{SummaryProvider: "primary"}, config)
	if err != nil {
		t.Fatalf("resolve summary provider: %v", err)
	}
	if ref != "primary" {
		t.Fatalf("expected registry ref, got %q", ref)
	}
}

// TestResolveSummaryProviderRef_Missing verifies missing registry entries error.
func TestResolveSummaryProviderRef_Missing(t *testing.T) {
	t.Parallel()
	config := core.DefaultConfig()
	config.Enrichment.ProviderRef = "missing"
	if _, err := resolveSummaryProviderRef(inspectOptions{}, config); err == nil {
		t.Fatalf("expected missing provider ref error")
	}
}

// TestResolveEmbeddingProviderRef_Missing verifies missing registry entries error.
func TestResolveEmbeddingProviderRef_Missing(t *testing.T) {
	t.Parallel()
	config := core.DefaultConfig()
	config.Embedding.ProviderRef = "missing"
	if _, err := resolveEmbeddingProviderRef(config); err == nil {
		t.Fatalf("expected missing embedding ref error")
	}
}

// TestParseFantasyProviderOptions_Unsupported verifies unsupported provider options.
func TestParseFantasyProviderOptions_Unsupported(t *testing.T) {
	t.Parallel()
	if _, err := parseFantasyProviderOptions("azure", false, map[string]any{"foo": "bar"}); err == nil {
		t.Fatalf("expected provider options error")
	}
}

// TestParseFantasyProviderOptions_Supported verifies supported options parsing.
func TestParseFantasyProviderOptions_Supported(t *testing.T) {
	t.Parallel()
	cases := []struct {
		provider string
		options  map[string]any
	}{
		{provider: providerTypeOpenAI, options: map[string]any{"user": "hylla"}},
		{provider: providerTypeOpenAICompat, options: map[string]any{"user": "hylla"}},
		{provider: providerTypeOpenRouter, options: map[string]any{"user": "hylla"}},
		{provider: providerTypeAnthropic, options: map[string]any{"send_reasoning": true}},
	}
	for _, testCase := range cases {
		opts, err := parseFantasyProviderOptions(testCase.provider, false, testCase.options)
		if err != nil {
			t.Fatalf("parse provider options for %s: %v", testCase.provider, err)
		}
		if opts == nil {
			t.Fatalf("expected provider options for %s", testCase.provider)
		}
	}
}

// TestParseFantasyProviderOptions_OpenAIResponses verifies OpenAI Responses options parsing.
func TestParseFantasyProviderOptions_OpenAIResponses(t *testing.T) {
	t.Parallel()
	opts, err := parseFantasyProviderOptions(providerTypeOpenAI, true, map[string]any{
		"strict_json_schema": true,
		"max_tool_calls":     8,
	})
	if err != nil {
		t.Fatalf("parse responses provider options: %v", err)
	}
	if opts == nil {
		t.Fatalf("expected parsed OpenAI Responses provider options")
	}
}

// TestResolveGoogleBackend_ProjectLocation verifies vertex enablement when project and location are set.
func TestResolveGoogleBackend_ProjectLocation(t *testing.T) {
	t.Parallel()
	useVertex, err := resolveGoogleBackend(core.ProviderConfig{GoogleProject: "proj", GoogleLocation: "loc"})
	if err != nil {
		t.Fatalf("resolve google backend: %v", err)
	}
	if !useVertex {
		t.Fatalf("expected vertex backend")
	}
}

// TestRequireAPIKeyWithEnv_Optional verifies optional key handling.
func TestRequireAPIKeyWithEnv_Optional(t *testing.T) {
	t.Parallel()
	value, err := requireAPIKeyWithEnv("", "", false)
	if err != nil {
		t.Fatalf("require api key optional: %v", err)
	}
	if value != "" {
		t.Fatalf("expected empty optional key, got %q", value)
	}
}

// TestResolveObjectMode_Auto verifies supported object mode parsing.
func TestResolveObjectMode_Auto(t *testing.T) {
	t.Parallel()
	mode, err := resolveObjectMode("auto")
	if err != nil {
		t.Fatalf("resolve object mode: %v", err)
	}
	if !strings.EqualFold(string(mode), "auto") {
		t.Fatalf("expected auto mode, got %q", mode)
	}
}

// TestResolveObjectMode_DefaultJSON verifies empty values default to JSON mode.
func TestResolveObjectMode_DefaultJSON(t *testing.T) {
	t.Parallel()
	mode, err := resolveObjectMode("")
	if err != nil {
		t.Fatalf("resolve object mode: %v", err)
	}
	if !strings.EqualFold(string(mode), "json") {
		t.Fatalf("expected json mode, got %q", mode)
	}
}
