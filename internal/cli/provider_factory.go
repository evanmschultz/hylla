// Package cli wires CLI commands to application services.
package cli

import (
	"fmt"
	"os"
	"strings"

	fantasyai "charm.land/fantasy"
	fantasyanthropic "charm.land/fantasy/providers/anthropic"
	fantasyazure "charm.land/fantasy/providers/azure"
	fantasybedrock "charm.land/fantasy/providers/bedrock"
	fantasygoogle "charm.land/fantasy/providers/google"
	fantasyopenai "charm.land/fantasy/providers/openai"
	fantasyopenaicompat "charm.land/fantasy/providers/openaicompat"
	fantasyopenrouter "charm.land/fantasy/providers/openrouter"
	fantasyadapter "github.com/evanmschultz/hylla/internal/adapters/enrich/fantasy"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

const (
	// providerDriverFantasy selects the fantasy adapters.
	providerDriverFantasy = "fantasy"

	// providerTypeOpenAI identifies the OpenAI provider type.
	providerTypeOpenAI = "openai"
	// providerTypeAnthropic identifies the Anthropic provider type.
	providerTypeAnthropic = "anthropic"
	// providerTypeOpenAICompat identifies the OpenAI-compatible provider type.
	providerTypeOpenAICompat = "openai-compat"
	// providerTypeOpenRouter identifies the OpenRouter provider type.
	providerTypeOpenRouter = "openrouter"
	// providerTypeAzure identifies the Azure OpenAI provider type.
	providerTypeAzure = "azure"
	// providerTypeBedrock identifies the Bedrock provider type.
	providerTypeBedrock = "bedrock"
	// providerTypeGoogle identifies the Google provider type.
	providerTypeGoogle = "google"

	// openRouterKeyEnv is the OpenRouter API key env var.
	openRouterKeyEnv = "OPENROUTER_API_KEY"
)

// providerMeta captures provider metadata used for enrichment provenance.
type providerMeta struct {
	Provider  string
	Interface string
}

// providerFactory builds provider adapters from config.
type providerFactory struct {
	config core.Config
	logger ports.Logger
}

// newProviderFactory constructs a provider factory.
func newProviderFactory(logger ports.Logger, config core.Config) providerFactory {
	return providerFactory{
		config: config,
		logger: logger,
	}
}

// buildSummaryProvider builds the summary provider from the registry.
func (f providerFactory) buildSummaryProvider(ref string) (ports.EnrichmentPort, providerMeta, error) {
	cfg, driver, providerType, err := f.lookupProviderConfig(ref)
	if err != nil {
		return nil, providerMeta{}, err
	}
	if driver != providerDriverFantasy {
		return nil, providerMeta{}, fmt.Errorf("unsupported provider driver %q", cfg.Driver)
	}
	cfg = normalizeSummaryProviderConfig(ref, providerType, cfg, f.logger)
	port, meta, err := f.buildFantasyProvider(ref, providerType, false, cfg)
	if err != nil {
		return nil, meta, err
	}
	guard, err := newStructuredModelGuard(meta.Provider, loadStructuredModelAllowlistFallback(f.logger), port)
	if err != nil {
		return nil, meta, err
	}
	return guard, meta, nil
}

// buildEmbeddingProvider builds the embedding provider from the registry.
func (f providerFactory) buildEmbeddingProvider(ref string) (ports.EnrichmentPort, error) {
	port, _, err := f.buildRegistryProvider(ref, true)
	return port, err
}

// buildRegistryProvider builds a provider from the registry.
func (f providerFactory) buildRegistryProvider(ref string, requireEmbedding bool) (ports.EnrichmentPort, providerMeta, error) {
	cfg, driver, providerType, err := f.lookupProviderConfig(ref)
	if err != nil {
		return nil, providerMeta{}, err
	}
	if driver != providerDriverFantasy {
		return nil, providerMeta{}, fmt.Errorf("unsupported provider driver %q", cfg.Driver)
	}
	return f.buildFantasyProvider(ref, providerType, requireEmbedding, cfg)
}

// lookupProviderConfig resolves one provider registry entry and normalizes its driver/type metadata.
func (f providerFactory) lookupProviderConfig(ref string) (core.ProviderConfig, string, string, error) {
	ref = strings.TrimSpace(ref)
	if ref == "" {
		return core.ProviderConfig{}, "", "", fmt.Errorf("provider_ref is empty")
	}
	cfg, ok := f.config.Providers[ref]
	if !ok {
		return core.ProviderConfig{}, "", "", fmt.Errorf("provider_ref %q not found in registry", ref)
	}
	driver := normalizeProviderDriver(cfg.Driver)
	if driver == "" {
		driver = providerDriverFantasy
	}
	providerType := normalizeProviderType(cfg.Type)
	if providerType == "" {
		return core.ProviderConfig{}, "", "", fmt.Errorf("provider %q type is empty", ref)
	}
	return cfg, driver, providerType, nil
}

// buildFantasyProvider builds Fantasy-based providers from the registry.
func (f providerFactory) buildFantasyProvider(ref, providerType string, requireEmbedding bool, cfg core.ProviderConfig) (ports.EnrichmentPort, providerMeta, error) {
	objectMode, err := resolveObjectMode(cfg.ObjectMode)
	if err != nil {
		return nil, providerMeta{}, err
	}
	providerOptions, err := parseFantasyProviderOptions(providerType, cfg.UseResponsesAPI, cfg.ProviderOptions)
	if err != nil {
		return nil, providerMeta{}, err
	}

	var provider fantasyai.Provider
	switch providerType {
	case providerTypeOpenAI:
		apiKey, err := requireAPIKeyWithEnv(cfg.APIKeyEnv, openAIKeyEnv, true)
		if err != nil {
			return nil, providerMeta{}, err
		}
		opts := []fantasyopenai.Option{
			fantasyopenai.WithName(ref),
			fantasyopenai.WithAPIKey(apiKey),
		}
		if cfg.BaseURL != "" {
			opts = append(opts, fantasyopenai.WithBaseURL(cfg.BaseURL))
		}
		if len(cfg.Headers) > 0 {
			opts = append(opts, fantasyopenai.WithHeaders(cfg.Headers))
		}
		if cfg.Organization != "" {
			opts = append(opts, fantasyopenai.WithOrganization(cfg.Organization))
		}
		if cfg.Project != "" {
			opts = append(opts, fantasyopenai.WithProject(cfg.Project))
		}
		if cfg.UseResponsesAPI {
			opts = append(opts, fantasyopenai.WithUseResponsesAPI())
		}
		if objectMode != "" {
			opts = append(opts, fantasyopenai.WithObjectMode(objectMode))
		}
		provider, err = fantasyopenai.New(opts...)
		if err != nil {
			return nil, providerMeta{}, fmt.Errorf("fantasy openai provider: %w", err)
		}
	case providerTypeOpenAICompat:
		apiKey, err := requireAPIKeyWithEnv(cfg.APIKeyEnv, "", false)
		if err != nil {
			return nil, providerMeta{}, err
		}
		opts := []fantasyopenaicompat.Option{
			fantasyopenaicompat.WithName(ref),
		}
		if cfg.BaseURL != "" {
			opts = append(opts, fantasyopenaicompat.WithBaseURL(cfg.BaseURL))
		}
		if apiKey != "" {
			opts = append(opts, fantasyopenaicompat.WithAPIKey(apiKey))
		}
		if len(cfg.Headers) > 0 {
			opts = append(opts, fantasyopenaicompat.WithHeaders(cfg.Headers))
		}
		if cfg.UseResponsesAPI {
			opts = append(opts, fantasyopenaicompat.WithUseResponsesAPI())
		}
		if objectMode != "" {
			opts = append(opts, fantasyopenaicompat.WithObjectMode(objectMode))
		}
		provider, err = fantasyopenaicompat.New(opts...)
		if err != nil {
			return nil, providerMeta{}, fmt.Errorf("fantasy openai-compat provider: %w", err)
		}
	case providerTypeOpenRouter:
		if cfg.BaseURL != "" {
			return nil, providerMeta{}, fmt.Errorf("openrouter does not support base_url overrides")
		}
		apiKey, err := requireAPIKeyWithEnv(cfg.APIKeyEnv, openRouterKeyEnv, true)
		if err != nil {
			return nil, providerMeta{}, err
		}
		opts := []fantasyopenrouter.Option{
			fantasyopenrouter.WithName(ref),
			fantasyopenrouter.WithAPIKey(apiKey),
		}
		if len(cfg.Headers) > 0 {
			opts = append(opts, fantasyopenrouter.WithHeaders(cfg.Headers))
		}
		if objectMode != "" {
			opts = append(opts, fantasyopenrouter.WithObjectMode(objectMode))
		}
		provider, err = fantasyopenrouter.New(opts...)
		if err != nil {
			return nil, providerMeta{}, fmt.Errorf("fantasy openrouter provider: %w", err)
		}
	case providerTypeAnthropic:
		apiKey, err := requireAPIKeyWithEnv(cfg.APIKeyEnv, anthropicKeyEnv, true)
		if err != nil {
			return nil, providerMeta{}, err
		}
		opts := []fantasyanthropic.Option{
			fantasyanthropic.WithName(ref),
			fantasyanthropic.WithAPIKey(apiKey),
		}
		if cfg.BaseURL != "" {
			opts = append(opts, fantasyanthropic.WithBaseURL(cfg.BaseURL))
		}
		if len(cfg.Headers) > 0 {
			opts = append(opts, fantasyanthropic.WithHeaders(cfg.Headers))
		}
		if cfg.VertexProject != "" && cfg.VertexLocation != "" {
			opts = append(opts, fantasyanthropic.WithVertex(cfg.VertexProject, cfg.VertexLocation))
		}
		if cfg.SkipAuth {
			opts = append(opts, fantasyanthropic.WithSkipAuth(true))
		}
		if objectMode != "" {
			opts = append(opts, fantasyanthropic.WithObjectMode(objectMode))
		}
		provider, err = fantasyanthropic.New(opts...)
		if err != nil {
			return nil, providerMeta{}, fmt.Errorf("fantasy anthropic provider: %w", err)
		}
	case providerTypeAzure:
		apiKey, err := requireAPIKeyWithEnv(cfg.APIKeyEnv, "", false)
		if err != nil {
			return nil, providerMeta{}, err
		}
		opts := []fantasyazure.Option{}
		if cfg.BaseURL != "" {
			opts = append(opts, fantasyazure.WithBaseURL(cfg.BaseURL))
		}
		if apiKey != "" {
			opts = append(opts, fantasyazure.WithAPIKey(apiKey))
		}
		if len(cfg.Headers) > 0 {
			opts = append(opts, fantasyazure.WithHeaders(cfg.Headers))
		}
		if cfg.AzureAPIVersion != "" {
			opts = append(opts, fantasyazure.WithAPIVersion(cfg.AzureAPIVersion))
		}
		if cfg.UseResponsesAPI {
			opts = append(opts, fantasyazure.WithUseResponsesAPI())
		}
		provider, err = fantasyazure.New(opts...)
		if err != nil {
			return nil, providerMeta{}, fmt.Errorf("fantasy azure provider: %w", err)
		}
	case providerTypeBedrock:
		apiKey, err := requireAPIKeyWithEnv(cfg.APIKeyEnv, "", false)
		if err != nil {
			return nil, providerMeta{}, err
		}
		opts := []fantasybedrock.Option{}
		if apiKey != "" {
			opts = append(opts, fantasybedrock.WithAPIKey(apiKey))
		}
		if len(cfg.Headers) > 0 {
			opts = append(opts, fantasybedrock.WithHeaders(cfg.Headers))
		}
		if cfg.SkipAuth {
			opts = append(opts, fantasybedrock.WithSkipAuth(true))
		}
		provider, err = fantasybedrock.New(opts...)
		if err != nil {
			return nil, providerMeta{}, fmt.Errorf("fantasy bedrock provider: %w", err)
		}
	case providerTypeGoogle:
		opts := []fantasygoogle.Option{
			fantasygoogle.WithName(ref),
		}
		if cfg.BaseURL != "" {
			opts = append(opts, fantasygoogle.WithBaseURL(cfg.BaseURL))
		}
		if len(cfg.Headers) > 0 {
			opts = append(opts, fantasygoogle.WithHeaders(cfg.Headers))
		}
		if cfg.SkipAuth {
			opts = append(opts, fantasygoogle.WithSkipAuth(true))
		}
		if objectMode != "" {
			opts = append(opts, fantasygoogle.WithObjectMode(objectMode))
		}
		useVertex, err := resolveGoogleBackend(cfg)
		if err != nil {
			return nil, providerMeta{}, err
		}
		if useVertex {
			opts = append(opts, fantasygoogle.WithVertex(cfg.GoogleProject, cfg.GoogleLocation))
		} else {
			apiKey, err := requireAPIKeyWithEnv(cfg.APIKeyEnv, "", true)
			if err != nil {
				return nil, providerMeta{}, err
			}
			opts = append(opts, fantasygoogle.WithGeminiAPIKey(apiKey))
		}
		provider, err = fantasygoogle.New(opts...)
		if err != nil {
			return nil, providerMeta{}, fmt.Errorf("fantasy google provider: %w", err)
		}
	default:
		return nil, providerMeta{}, fmt.Errorf("unsupported fantasy provider type %q", providerType)
	}

	if requireEmbedding {
		if _, ok := provider.(fantasyai.EmbeddingProvider); !ok {
			return nil, providerMeta{}, fmt.Errorf("provider %q does not support embeddings", ref)
		}
	}

	client, err := fantasyadapter.NewClient(provider, providerOptions, providerType)
	if err != nil {
		return nil, providerMeta{}, err
	}
	return client, providerMeta{Provider: providerType, Interface: providerDriverFantasy}, nil
}

// resolveSummaryProviderRef resolves the summary provider registry key.
func resolveSummaryProviderRef(options inspectOptions, config core.Config) (string, error) {
	if override := strings.TrimSpace(options.SummaryProvider); override != "" {
		if _, ok := config.Providers[override]; !ok {
			return "", fmt.Errorf("summary provider_ref %q not found in registry", override)
		}
		return override, nil
	}
	ref := strings.TrimSpace(config.Enrichment.ProviderRef)
	if ref == "" {
		return "", fmt.Errorf("summary provider_ref is empty")
	}
	if _, ok := config.Providers[ref]; !ok {
		return "", fmt.Errorf("summary provider_ref %q not found in registry", ref)
	}
	return ref, nil
}

// resolveEmbeddingProviderRef resolves the embedding provider registry key.
func resolveEmbeddingProviderRef(config core.Config) (string, error) {
	ref := strings.TrimSpace(config.Embedding.ProviderRef)
	if ref == "" {
		return "", fmt.Errorf("embedding provider_ref is empty")
	}
	if _, ok := config.Providers[ref]; !ok {
		return "", fmt.Errorf("embedding provider_ref %q not found in registry", ref)
	}
	return ref, nil
}

// normalizeProviderType normalizes provider type aliases.
func normalizeProviderType(value string) string {
	value = strings.ToLower(strings.TrimSpace(value))
	switch value {
	case "openaicompat", "openai_compat", "openai-compat":
		return providerTypeOpenAICompat
	default:
		return value
	}
}

// normalizeProviderDriver normalizes provider driver values.
func normalizeProviderDriver(value string) string {
	return strings.ToLower(strings.TrimSpace(value))
}

// requireAPIKeyWithEnv fetches an API key with optional fallback env name.
func requireAPIKeyWithEnv(envName string, fallbackEnv string, required bool) (string, error) {
	envName = strings.TrimSpace(envName)
	if envName == "" {
		envName = strings.TrimSpace(fallbackEnv)
	}
	if envName == "" {
		if required {
			return "", fmt.Errorf("api_key_env is required for this provider")
		}
		return "", nil
	}
	value := strings.TrimSpace(os.Getenv(envName))
	if value == "" && required {
		return "", fmt.Errorf("%s is required for this provider", envName)
	}
	return value, nil
}

// resolveObjectMode converts string config values into fantasy object modes.
func resolveObjectMode(value string) (fantasyai.ObjectMode, error) {
	mode := strings.ToLower(strings.TrimSpace(value))
	switch mode {
	case "":
		return fantasyai.ObjectModeJSON, nil
	case "auto":
		return fantasyai.ObjectModeAuto, nil
	case "json":
		return fantasyai.ObjectModeJSON, nil
	case "tool":
		return fantasyai.ObjectModeTool, nil
	case "text":
		return fantasyai.ObjectModeText, nil
	default:
		return "", fmt.Errorf("unsupported object_mode %q", value)
	}
}

// normalizeSummaryProviderConfig adjusts summary-provider settings for known provider-specific reliability issues.
func normalizeSummaryProviderConfig(ref, providerType string, cfg core.ProviderConfig, logger ports.Logger) core.ProviderConfig {
	if !shouldForceTextSummaryObjectMode(ref, providerType, cfg) {
		return cfg
	}
	// Fantasy's openai-compat provider rewrites json back to tool mode, so text is the
	// only reliable non-tool structured-output path we can force from Hylla.
	cfg.ObjectMode = "text"
	if logger != nil {
		logger.Warn("overriding summary provider object_mode to text for ollama structured output reliability", "provider_ref", ref, "provider_type", providerType, "base_url", cfg.BaseURL)
	}
	return cfg
}

// shouldForceTextSummaryObjectMode reports whether summary providers should avoid tool mode for structured output reliability.
func shouldForceTextSummaryObjectMode(ref, providerType string, cfg core.ProviderConfig) bool {
	if providerType != providerTypeOpenAICompat {
		return false
	}
	if !strings.EqualFold(strings.TrimSpace(cfg.ObjectMode), "tool") {
		return false
	}
	baseURL := strings.ToLower(strings.TrimSpace(cfg.BaseURL))
	return strings.EqualFold(strings.TrimSpace(ref), "ollama") || strings.Contains(baseURL, "localhost:11434") || strings.Contains(baseURL, "127.0.0.1:11434")
}

// parseFantasyProviderOptions parses provider-specific options for Fantasy calls.
func parseFantasyProviderOptions(providerType string, useResponsesAPI bool, opts map[string]any) (fantasyai.ProviderOptions, error) {
	if len(opts) == 0 {
		return nil, nil
	}
	switch providerType {
	case providerTypeOpenAI:
		if useResponsesAPI {
			parsed, err := fantasyopenai.ParseResponsesOptions(opts)
			if err != nil {
				return nil, fmt.Errorf("parse openai responses provider options: %w", err)
			}
			return fantasyopenai.NewResponsesProviderOptions(parsed), nil
		}
		parsed, err := fantasyopenai.ParseOptions(opts)
		if err != nil {
			return nil, fmt.Errorf("parse openai provider options: %w", err)
		}
		return fantasyopenai.NewProviderOptions(parsed), nil
	case providerTypeOpenAICompat:
		parsed, err := fantasyopenaicompat.ParseOptions(opts)
		if err != nil {
			return nil, fmt.Errorf("parse openai-compat provider options: %w", err)
		}
		return fantasyopenaicompat.NewProviderOptions(parsed), nil
	case providerTypeOpenRouter:
		parsed, err := fantasyopenrouter.ParseOptions(opts)
		if err != nil {
			return nil, fmt.Errorf("parse openrouter provider options: %w", err)
		}
		return fantasyopenrouter.NewProviderOptions(parsed), nil
	case providerTypeAnthropic:
		parsed, err := fantasyanthropic.ParseOptions(opts)
		if err != nil {
			return nil, fmt.Errorf("parse anthropic provider options: %w", err)
		}
		return fantasyanthropic.NewProviderOptions(parsed), nil
	default:
		return nil, fmt.Errorf("provider_options not supported for provider type %q", providerType)
	}
}

// resolveGoogleBackend reports whether the Google provider should use Vertex.
func resolveGoogleBackend(cfg core.ProviderConfig) (bool, error) {
	if strings.EqualFold(cfg.GoogleBackend, "vertex") {
		if cfg.GoogleProject == "" || cfg.GoogleLocation == "" {
			return false, fmt.Errorf("google provider requires google_project and google_location for vertex backend")
		}
		return true, nil
	}
	if cfg.GoogleProject != "" || cfg.GoogleLocation != "" {
		if cfg.GoogleProject == "" || cfg.GoogleLocation == "" {
			return false, fmt.Errorf("google provider requires both google_project and google_location")
		}
		return true, nil
	}
	return false, nil
}
