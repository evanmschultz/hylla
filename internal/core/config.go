// Package core holds language-agnostic domain types shared across services.
package core

import "time"

const (
	// DefaultChatMaxTokens caps TUI chat output tokens when chat.max_tokens is not overridden.
	DefaultChatMaxTokens = 8192
	// DefaultChatPromptTokenLimit caps chat prompt input tokens before oldest turns are trimmed.
	DefaultChatPromptTokenLimit = 48000
	// DefaultChatPlannerMaxSteps is the baseline MCP planner step budget for graph chat.
	DefaultChatPlannerMaxSteps = 16
	// DefaultChatPlannerMaxToolCalls caps tool invocations per planner step.
	DefaultChatPlannerMaxToolCalls = 4
	// DefaultChatPlannerNoProgressLimit bounds repeated no-progress planner steps before final synthesis.
	DefaultChatPlannerNoProgressLimit = 3
)

// EmbeddingOversizePolicy controls how oversized embedding inputs are handled.
type EmbeddingOversizePolicy string

const (
	// EmbeddingOversizePolicyChunkAverage chunks oversized inputs, embeds each chunk, and recombines them.
	EmbeddingOversizePolicyChunkAverage EmbeddingOversizePolicy = "chunk_average"
	// EmbeddingOversizePolicyTruncate trims oversized inputs to the configured token limit before embedding.
	EmbeddingOversizePolicyTruncate EmbeddingOversizePolicy = "truncate"
	// EmbeddingOversizePolicySkip drops oversized inputs instead of sending them upstream.
	EmbeddingOversizePolicySkip EmbeddingOversizePolicy = "skip"
)

// Config captures runtime configuration resolved from files, env, and CLI flags.
type Config struct {
	// Meta holds non-serialized config metadata.
	Meta ConfigMeta `toml:"-"`
	// Dgraph configures the Dgraph connection.
	Dgraph DgraphConfig `toml:"dgraph"`
	// MCP configures the MCP server defaults.
	MCP MCPConfig `toml:"mcp"`
	// Graphs registers named graph backends for MCP.
	Graphs GraphRegistry `toml:"graphs"`
	// CLI configures CLI defaults.
	CLI CLIConfig `toml:"cli"`
	// Chat configures chat defaults for the TUI.
	Chat ChatConfig `toml:"chat"`
	// Providers holds the named provider registry.
	Providers ProviderRegistry `toml:"providers"`
	// Enrichment configures summary generation.
	Enrichment EnrichmentConfig `toml:"enrichment"`
	// Embedding configures embedding generation.
	Embedding EmbeddingConfig `toml:"embedding"`
	// Metadata configures runtime metadata refresh and cache behavior for structured models and pricing.
	Metadata MetadataConfig `toml:"metadata"`
	// LSP configures language server settings.
	LSP LSPConfig `toml:"lsp"`
	// Ingest configures ingest orchestration.
	Ingest IngestConfig `toml:"ingest"`
	// TUI configures interactive TUI behavior toggles.
	TUI TUIConfig `toml:"tui"`
}

// ConfigMeta captures config metadata that is not serialized in TOML.
type ConfigMeta struct {
	// ConfigPath records the resolved config file path when present.
	ConfigPath string `toml:"-"`
}

// MCPConfig configures MCP defaults.
type MCPConfig struct {
	// DefaultGraph selects the default graph registry key.
	DefaultGraph string `toml:"default_graph"`
	// AuthMode selects the MCP auth mode (none|oauth).
	AuthMode string `toml:"auth_mode"`
	// StrictGraphRef requires explicit graph selection when multiple graphs exist.
	StrictGraphRef *bool `toml:"strict_graph_ref"`
	// DiscoverRepoGraph enables repo-local graph discovery from the current directory.
	DiscoverRepoGraph *bool `toml:"discover_repo_graph"`
	// DiscoverLocalGraphs enables local graph discovery from configured paths.
	DiscoverLocalGraphs *bool `toml:"discover_local_graphs"`
	// LocalGraphPaths lists local repo roots or manifest files for discovery.
	LocalGraphPaths []string `toml:"local_graph_paths"`
}

// GraphRegistry maps graph IDs to graph configuration.
type GraphRegistry map[string]GraphConfig

// GraphConfig describes a graph backend configuration.
type GraphConfig struct {
	// Backend selects the graph backend (dgraph|hylla).
	Backend string `toml:"backend"`
	// Addr is the Dgraph gRPC address for the graph.
	Addr string `toml:"addr"`
	// BaseURL is the Hylla API base URL for remote graphs.
	BaseURL string `toml:"base_url"`
	// AuthEnv names the environment variable used for remote auth.
	AuthEnv string `toml:"auth_env"`
	// GraphDir points to a local graph data directory (optional).
	GraphDir string `toml:"graph_dir"`
}

// DgraphConfig configures the Dgraph connection.
type DgraphConfig struct {
	Addr string `toml:"addr"`
}

// CLIConfig configures CLI defaults.
type CLIConfig struct {
	// LogFile configures the optional log file path for CLI and TUI diagnostics.
	LogFile  string `toml:"log_file"`
	LogLevel string `toml:"log_level"`
}

// ChatConfig configures TUI chat defaults.
type ChatConfig struct {
	// ProviderRef selects a provider from the registry for chat.
	ProviderRef string `toml:"provider_ref"`
	// Model selects the default chat model.
	Model string `toml:"model"`
	// PromptTokenLimit caps prompt input tokens before older turns are trimmed.
	PromptTokenLimit int `toml:"prompt_token_limit"`
	// MaxTokens caps chat completion output tokens.
	MaxTokens int `toml:"max_tokens"`
	// PlannerMaxSteps sets the baseline MCP planner step budget for graph chat.
	PlannerMaxSteps int `toml:"planner_max_steps"`
	// PlannerMaxToolCalls caps MCP tool invocations per planner step.
	PlannerMaxToolCalls int `toml:"planner_max_tool_calls"`
	// PlannerNoProgressLimit bounds repeated no-progress steps before forced final synthesis.
	PlannerNoProgressLimit int `toml:"planner_no_progress_limit"`
}

// ProviderRegistry maps provider IDs to provider configuration.
type ProviderRegistry map[string]ProviderConfig

// ProviderConfig describes a provider entry in the registry.
type ProviderConfig struct {
	// Driver selects the provider driver (fantasy).
	Driver string `toml:"driver"`
	// Type selects the provider type (openai|anthropic|openai-compat|openrouter|azure|bedrock|google).
	Type string `toml:"type"`
	// APIKeyEnv names the environment variable containing the API key.
	APIKeyEnv string `toml:"api_key_env"`
	// BaseURL overrides the provider base URL when supported.
	BaseURL string `toml:"base_url"`
	// Headers injects provider request headers when supported.
	Headers map[string]string `toml:"headers"`
	// ObjectMode selects the structured output mode (auto|json|tool|text). Empty defaults to json.
	ObjectMode string `toml:"object_mode"`
	// ProviderOptions configures provider-specific request options.
	ProviderOptions map[string]any `toml:"provider_options"`
	// UseResponsesAPI enables OpenAI Responses API when supported.
	UseResponsesAPI bool `toml:"use_responses_api"`
	// Organization sets the OpenAI organization header when supported.
	Organization string `toml:"organization"`
	// Project sets the OpenAI project header when supported.
	Project string `toml:"project"`
	// VertexProject selects the Vertex AI project for Anthropic/Google providers.
	VertexProject string `toml:"vertex_project"`
	// VertexLocation selects the Vertex AI location for Anthropic/Google providers.
	VertexLocation string `toml:"vertex_location"`
	// SkipAuth disables auth for providers that support it.
	SkipAuth bool `toml:"skip_auth"`
	// AzureAPIVersion overrides the Azure OpenAI API version.
	AzureAPIVersion string `toml:"azure_api_version"`
	// GoogleBackend selects the Google backend (gemini|vertex).
	GoogleBackend string `toml:"google_backend"`
	// GoogleProject selects the Google project when using Vertex.
	GoogleProject string `toml:"google_project"`
	// GoogleLocation selects the Google location when using Vertex.
	GoogleLocation string `toml:"google_location"`
}

// EnrichmentConfig configures summary generation.
type EnrichmentConfig struct {
	// ProviderRef selects a provider from the registry.
	ProviderRef string        `toml:"provider_ref"`
	Model       string        `toml:"model"`
	Version     string        `toml:"version"`
	MaxTokens   int           `toml:"max_tokens"`
	Temperature float64       `toml:"temperature"`
	Timeout     time.Duration `toml:"timeout"`
	RetryMax    int           `toml:"retry_max"`
	BudgetCalls int           `toml:"budget_calls"`
}

// EmbeddingConfig configures embedding generation.
type EmbeddingConfig struct {
	// ProviderRef selects a provider from the registry.
	ProviderRef  string        `toml:"provider_ref"`
	Model        string        `toml:"model"`
	Dimensions   int           `toml:"dimensions"`
	Timeout      time.Duration `toml:"timeout"`
	RetryMax     int           `toml:"retry_max"`
	BudgetCalls  int           `toml:"budget_calls"`
	BudgetInputs int           `toml:"budget_inputs"`
	// MaxInputTokens caps a single embedding input before oversize handling kicks in.
	MaxInputTokens int `toml:"max_input_tokens"`
	// ChunkTokens targets the per-chunk size when chunking oversized embedding inputs.
	ChunkTokens int `toml:"chunk_tokens"`
	// OversizePolicy selects chunk_average|truncate|skip for oversized embedding inputs.
	OversizePolicy EmbeddingOversizePolicy `toml:"oversize_policy"`
}

// MetadataConfig configures runtime metadata refresh for structured models and pricing.
type MetadataConfig struct {
	// Enabled toggles runtime metadata refresh and cache usage.
	Enabled *bool `toml:"enabled"`
	// SourceBaseURL is the remote base URL that hosts the canonical JSON metadata files.
	SourceBaseURL string `toml:"source_base_url"`
	// StructuredURL optionally overrides the structured-model JSON URL.
	StructuredURL string `toml:"structured_url"`
	// PricingURL optionally overrides the pricing JSON URL.
	PricingURL string `toml:"pricing_url"`
	// CacheDir overrides the local metadata cache directory.
	CacheDir string `toml:"cache_dir"`
	// RefreshTTL controls how often a long-running process refreshes cached metadata.
	RefreshTTL time.Duration `toml:"refresh_ttl"`
	// FetchTimeout bounds one metadata fetch attempt.
	FetchTimeout time.Duration `toml:"fetch_timeout"`
	// BackgroundRefresh enables a ticker loop in long-running processes.
	BackgroundRefresh *bool `toml:"background_refresh"`
}

// LSPConfig configures language server settings.
type LSPConfig struct {
	// CacheDir overrides the default cache root for LSP and Go tool caches.
	CacheDir string `toml:"cache_dir"`
	// DebugLogging enables gopls logfiles and rpc tracing for diagnostics.
	DebugLogging bool          `toml:"debug_logging"`
	Timeout      time.Duration `toml:"timeout"`
}

// IngestConfig configures ingest orchestration.
type IngestConfig struct {
	// EnrichmentMode selects structural_only|embeddings_only|full_enrichment.
	EnrichmentMode string `toml:"enrichment_mode"`
	// TempDir overrides the base directory for temporary ingest clones.
	TempDir string `toml:"temp_dir"`
}

// TUIConfig configures interactive UI behavior preferences.
type TUIConfig struct {
	// ShowHomeOnStartup controls whether the home/command modal opens on launch.
	ShowHomeOnStartup *bool `toml:"show_home_on_startup"`
	// ShowPrereqSetupOnStartup controls whether prereq setup prompts open on launch.
	ShowPrereqSetupOnStartup *bool `toml:"show_prereq_setup_on_startup"`
	// ShowPlannerProgress controls whether planner/tool progress rows are visible in graph chat.
	ShowPlannerProgress *bool `toml:"show_planner_progress"`
	// ConfirmAutoPorts controls whether auto-selected ports require confirmation.
	ConfirmAutoPorts *bool `toml:"confirm_auto_ports"`
}

// DefaultConfig returns the baseline configuration values.
func DefaultConfig() Config {
	return Config{
		Dgraph: DgraphConfig{
			Addr: "localhost:9080",
		},
		MCP: MCPConfig{
			DefaultGraph:        "local",
			AuthMode:            "none",
			StrictGraphRef:      boolPtr(true),
			DiscoverRepoGraph:   boolPtr(true),
			DiscoverLocalGraphs: boolPtr(false),
		},
		CLI: CLIConfig{
			LogFile:  "",
			LogLevel: "",
		},
		Chat: ChatConfig{
			ProviderRef:            "",
			Model:                  "",
			PromptTokenLimit:       DefaultChatPromptTokenLimit,
			MaxTokens:              DefaultChatMaxTokens,
			PlannerMaxSteps:        DefaultChatPlannerMaxSteps,
			PlannerMaxToolCalls:    DefaultChatPlannerMaxToolCalls,
			PlannerNoProgressLimit: DefaultChatPlannerNoProgressLimit,
		},
		Graphs:    GraphRegistry{},
		Providers: ProviderRegistry{},
		Enrichment: EnrichmentConfig{
			Model:       "gpt-4o-mini-2024-07-18",
			MaxTokens:   256,
			Temperature: 0,
			Timeout:     30 * time.Second,
			RetryMax:    4,
			BudgetCalls: 200,
		},
		Embedding: EmbeddingConfig{
			Model:          "text-embedding-3-small",
			Dimensions:     0,
			Timeout:        30 * time.Second,
			RetryMax:       2,
			BudgetCalls:    1000,
			BudgetInputs:   20000,
			MaxInputTokens: 8000,
			ChunkTokens:    2000,
			OversizePolicy: EmbeddingOversizePolicyChunkAverage,
		},
		Metadata: MetadataConfig{
			Enabled:           boolPtr(true),
			RefreshTTL:        12 * time.Hour,
			FetchTimeout:      30 * time.Second,
			BackgroundRefresh: boolPtr(true),
		},
		LSP: LSPConfig{
			CacheDir: "",
			Timeout:  30 * time.Second,
		},
		Ingest: IngestConfig{
			EnrichmentMode: EnrichmentModeEmbeddingsOnly,
		},
		TUI: TUIConfig{
			ShowHomeOnStartup:        boolPtr(true),
			ShowPrereqSetupOnStartup: boolPtr(true),
			ShowPlannerProgress:      boolPtr(true),
			ConfirmAutoPorts:         boolPtr(true),
		},
	}
}

// HomeOnStartup reports whether the home modal should open on app launch.
func (c TUIConfig) HomeOnStartup() bool {
	if c.ShowHomeOnStartup == nil {
		return true
	}
	return *c.ShowHomeOnStartup
}

// PrereqSetupOnStartup reports whether launch-time prereq prompts are enabled.
func (c TUIConfig) PrereqSetupOnStartup() bool {
	if c.ShowPrereqSetupOnStartup == nil {
		return true
	}
	return *c.ShowPrereqSetupOnStartup
}

// PlannerProgressVisible reports whether graph-chat planner progress rows should render.
func (c TUIConfig) PlannerProgressVisible() bool {
	if c.ShowPlannerProgress == nil {
		return true
	}
	return *c.ShowPlannerProgress
}

// AutoPortConfirmation reports whether proposed auto-port changes need explicit confirmation.
func (c TUIConfig) AutoPortConfirmation() bool {
	if c.ConfirmAutoPorts == nil {
		return true
	}
	return *c.ConfirmAutoPorts
}

// boolPtr returns a pointer to the provided bool value.
func boolPtr(value bool) *bool {
	return &value
}
