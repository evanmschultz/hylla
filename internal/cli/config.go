// Package cli wires CLI commands to application services.
package cli

import (
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/BurntSushi/toml"
	"github.com/evanmschultz/hylla/internal/core"
)

const (
	// configPathEnv is the environment variable for config path overrides.
	configPathEnv = "HYLLA_CONFIG"
	// configDirName is the project-local config directory name.
	configDirName = ".hylla"
	// configFileName is the config file name within configDirName.
	configFileName = "config.toml"
	// logLevelEnv overrides the CLI log level.
	logLevelEnv = "HYLLA_LOG_LEVEL"
	// logFileEnv overrides the CLI log file path.
	logFileEnv = "HYLLA_LOG_FILE"
	// summaryProviderRefEnv overrides the summary provider registry selection.
	summaryProviderRefEnv = "HYLLA_SUMMARY_PROVIDER_REF"
	// embeddingProviderRefEnv overrides the embedding provider registry selection.
	embeddingProviderRefEnv = "HYLLA_EMBEDDING_PROVIDER_REF"
	// summaryModelEnv overrides the summary model selection.
	summaryModelEnv = "HYLLA_SUMMARY_MODEL"
	// embeddingModelEnv overrides the embedding model selection.
	embeddingModelEnv = "HYLLA_EMBEDDING_MODEL"
	// chatProviderRefEnv overrides the chat provider registry selection.
	chatProviderRefEnv = "HYLLA_CHAT_PROVIDER_REF"
	// chatModelEnv overrides the chat model selection.
	chatModelEnv = "HYLLA_CHAT_MODEL"
	// metadataEnabledEnv overrides the runtime metadata refresh enablement.
	metadataEnabledEnv = "HYLLA_METADATA_ENABLED"
	// metadataSourceBaseURLEnv overrides the remote metadata base URL.
	metadataSourceBaseURLEnv = "HYLLA_METADATA_SOURCE_BASE_URL"
	// metadataStructuredURLEnv overrides the structured model metadata URL.
	metadataStructuredURLEnv = "HYLLA_METADATA_STRUCTURED_URL"
	// metadataPricingURLEnv overrides the pricing metadata URL.
	metadataPricingURLEnv = "HYLLA_METADATA_PRICING_URL"
	// metadataCacheDirEnv overrides the runtime metadata cache directory.
	metadataCacheDirEnv = "HYLLA_METADATA_CACHE_DIR"
	// metadataRefreshTTLEnv overrides the runtime metadata refresh TTL.
	metadataRefreshTTLEnv = "HYLLA_METADATA_REFRESH_TTL"
	// metadataFetchTimeoutEnv overrides the runtime metadata fetch timeout.
	metadataFetchTimeoutEnv = "HYLLA_METADATA_FETCH_TIMEOUT"
	// metadataBackgroundRefreshEnv overrides whether runtime metadata refresh runs in the background.
	metadataBackgroundRefreshEnv = "HYLLA_METADATA_BACKGROUND_REFRESH"
)

// ResolveConfig loads configuration using CLI flags, environment, and TOML files.
func ResolveConfig(options GlobalOptions) (core.Config, error) {
	config := core.DefaultConfig()
	resolvedPath, err := resolveConfigPath(options.ConfigPath)
	if err != nil {
		return core.Config{}, err
	}
	if !hasExplicitConfigPathOverride(options.ConfigPath) {
		resolvedPath, err = ensureStableHomeConfigPath(resolvedPath)
		if err != nil {
			return core.Config{}, err
		}
	}
	fileConfig, err := loadResolvedConfigFile(resolvedPath)
	if err != nil {
		return core.Config{}, err
	}
	if err := loadHyllaEnvFile(resolvedPath); err != nil {
		return core.Config{}, err
	}
	config = mergeConfig(config, fileConfig)
	config = applyEnvOverrides(config)
	config = applyGlobalOverrides(config, options)
	config.Meta.ConfigPath = resolvedPath
	config.CLI.LogFile, err = resolveDefaultLogFile(config.CLI.LogFile, resolvedPath)
	if err != nil {
		return core.Config{}, err
	}
	return config, nil
}

// hasExplicitConfigPathOverride reports whether CLI args or process env supplied a config path.
func hasExplicitConfigPathOverride(path string) bool {
	if strings.TrimSpace(path) != "" {
		return true
	}
	return strings.TrimSpace(os.Getenv(configPathEnv)) != ""
}

// ensureStableHomeConfigPath seeds the tracked stable-home config when default discovery would otherwise miss it.
func ensureStableHomeConfigPath(resolvedPath string) (string, error) {
	globalPath := resolveGlobalConfigPath()
	if globalPath == "" {
		return resolvedPath, nil
	}
	if fileExists(globalPath) {
		return globalPath, nil
	}
	if err := writeStableHomeConfig(globalPath); err != nil {
		return "", err
	}
	return globalPath, nil
}

// writeStableHomeConfig creates one first-run stable config file from the tracked template.
func writeStableHomeConfig(path string) error {
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		return fmt.Errorf("create hylla home dir: %w", err)
	}
	file, err := os.OpenFile(path, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0o600)
	if err != nil {
		if errors.Is(err, os.ErrExist) {
			return nil
		}
		return fmt.Errorf("create stable home config: %w", err)
	}
	defer func() {
		_ = file.Close()
	}()
	if _, err := io.WriteString(file, defaultHomeConfigTemplate); err != nil {
		return fmt.Errorf("write stable home config: %w", err)
	}
	return nil
}

// resolveDefaultLogFile returns a runtime default log path when no override is set.
func resolveDefaultLogFile(current string, configPath string) (string, error) {
	current = strings.TrimSpace(current)
	if current == "" {
		return runtimePathForConfigPath(configPath, hyllaLogsDirName, "hylla.log")
	}
	return resolveConfigRelativePath(configPath, current, "resolve log file")
}

// loadConfigFile loads TOML config from a path or default locations.
func loadConfigFile(path string) (core.Config, error) {
	resolved, err := resolveConfigPath(path)
	if err != nil {
		return core.Config{}, err
	}
	return loadResolvedConfigFile(resolved)
}

// loadResolvedConfigFile loads TOML config from one already-resolved path.
func loadResolvedConfigFile(resolved string) (core.Config, error) {
	overrides := core.Config{}
	if resolved == "" {
		return overrides, nil
	}
	meta, err := toml.DecodeFile(resolved, &overrides)
	if err != nil {
		return core.Config{}, fmt.Errorf("decode config file: %w", err)
	}
	if err := validateConfigForAPIKeys(meta, overrides); err != nil {
		return core.Config{}, err
	}
	return overrides, nil
}

// resolveConfigPath resolves a config path from explicit input, env, or defaults.
func resolveConfigPath(path string) (string, error) {
	path = strings.TrimSpace(path)
	if path == "" {
		if envPath := strings.TrimSpace(os.Getenv(configPathEnv)); envPath != "" {
			path = envPath
		}
	}
	if path != "" {
		return resolveExplicitConfigPath(path)
	}

	global := resolveGlobalConfigPath()
	if fileExists(global) {
		return global, nil
	}
	if found := findConfigInParents(defaultConfigRelativePath()); found != "" {
		return found, nil
	}
	return "", nil
}

// resolveExplicitConfigPath resolves an explicit config path, searching parents when relative.
func resolveExplicitConfigPath(path string) (string, error) {
	if filepath.IsAbs(path) {
		if !fileExists(path) {
			return "", fmt.Errorf("read config file: %w", os.ErrNotExist)
		}
		return filepath.Clean(path), nil
	}
	if fileExists(path) {
		abs, err := filepath.Abs(path)
		if err != nil {
			return "", fmt.Errorf("resolve config path: %w", err)
		}
		return abs, nil
	}
	if found := findConfigInParents(path); found != "" {
		return found, nil
	}
	return "", fmt.Errorf("read config file: %w", os.ErrNotExist)
}

// defaultConfigRelativePath returns the project-local config path suffix.
func defaultConfigRelativePath() string {
	return filepath.Join(configDirName, configFileName)
}

// resolveGlobalConfigPath returns the home-scoped default config path.
func resolveGlobalConfigPath() string {
	base, err := resolveHyllaHomeDir()
	if err != nil {
		return ""
	}
	return filepath.Clean(filepath.Join(base, configFileName))
}

// findConfigInParents walks up the directory tree to locate a config file.
func findConfigInParents(name string) string {
	cwd, err := os.Getwd()
	if err != nil {
		return ""
	}
	dir := cwd
	for {
		candidate := filepath.Join(dir, name)
		if fileExists(candidate) {
			abs, err := filepath.Abs(candidate)
			if err != nil {
				return candidate
			}
			return abs
		}
		parent := filepath.Dir(dir)
		if parent == dir {
			return ""
		}
		dir = parent
	}
}

// boolPtr returns a pointer to one bool for config overrides.
func boolPtr(value bool) *bool {
	return &value
}

// mergeConfig overlays non-zero values from overrides onto base.
func mergeConfig(base core.Config, overrides core.Config) core.Config {
	if overrides.Dgraph.Addr != "" {
		base.Dgraph.Addr = overrides.Dgraph.Addr
	}
	base.MCP = mergeMCPConfig(base.MCP, overrides.MCP)
	base.Graphs = mergeGraphs(base.Graphs, overrides.Graphs)
	if overrides.CLI.LogLevel != "" {
		base.CLI.LogLevel = overrides.CLI.LogLevel
	}
	if strings.TrimSpace(overrides.CLI.LogFile) != "" {
		base.CLI.LogFile = strings.TrimSpace(overrides.CLI.LogFile)
	}
	base.Providers = mergeProviders(base.Providers, overrides.Providers)
	base.Chat = mergeChat(base.Chat, overrides.Chat)
	base.Enrichment = mergeEnrichment(base.Enrichment, overrides.Enrichment)
	base.Embedding = mergeEmbedding(base.Embedding, overrides.Embedding)
	base.Metadata = mergeMetadata(base.Metadata, overrides.Metadata)
	if strings.TrimSpace(overrides.LSP.CacheDir) != "" {
		base.LSP.CacheDir = strings.TrimSpace(overrides.LSP.CacheDir)
	}
	base.LSP.DebugLogging = overrides.LSP.DebugLogging
	if overrides.LSP.Timeout != 0 {
		base.LSP.Timeout = overrides.LSP.Timeout
	}
	if strings.TrimSpace(overrides.Ingest.EnrichmentMode) != "" {
		base.Ingest.EnrichmentMode = strings.TrimSpace(overrides.Ingest.EnrichmentMode)
	}
	if strings.TrimSpace(overrides.Ingest.TempDir) != "" {
		base.Ingest.TempDir = strings.TrimSpace(overrides.Ingest.TempDir)
	}
	base.TUI = mergeTUI(base.TUI, overrides.TUI)
	return base
}

// mergeTUI merges TUI preference overrides when values are explicitly set.
func mergeTUI(base core.TUIConfig, overrides core.TUIConfig) core.TUIConfig {
	if overrides.ShowHomeOnStartup != nil {
		value := *overrides.ShowHomeOnStartup
		base.ShowHomeOnStartup = &value
	}
	if overrides.ShowPrereqSetupOnStartup != nil {
		value := *overrides.ShowPrereqSetupOnStartup
		base.ShowPrereqSetupOnStartup = &value
	}
	if overrides.ShowPlannerProgress != nil {
		value := *overrides.ShowPlannerProgress
		base.ShowPlannerProgress = &value
	}
	if overrides.ConfirmAutoPorts != nil {
		value := *overrides.ConfirmAutoPorts
		base.ConfirmAutoPorts = &value
	}
	return base
}

// mergeChat merges chat config overrides.
func mergeChat(base core.ChatConfig, overrides core.ChatConfig) core.ChatConfig {
	if strings.TrimSpace(overrides.ProviderRef) != "" {
		base.ProviderRef = strings.TrimSpace(overrides.ProviderRef)
	}
	if strings.TrimSpace(overrides.Model) != "" {
		base.Model = strings.TrimSpace(overrides.Model)
	}
	if overrides.PromptTokenLimit > 0 {
		base.PromptTokenLimit = overrides.PromptTokenLimit
	}
	if overrides.MaxTokens > 0 {
		base.MaxTokens = overrides.MaxTokens
	}
	if overrides.PlannerMaxSteps > 0 {
		base.PlannerMaxSteps = overrides.PlannerMaxSteps
	}
	if overrides.PlannerMaxToolCalls > 0 {
		base.PlannerMaxToolCalls = overrides.PlannerMaxToolCalls
	}
	if overrides.PlannerNoProgressLimit > 0 {
		base.PlannerNoProgressLimit = overrides.PlannerNoProgressLimit
	}
	return base
}

// mergeMCPConfig overlays MCP config overrides onto base.
func mergeMCPConfig(base, overrides core.MCPConfig) core.MCPConfig {
	if strings.TrimSpace(overrides.DefaultGraph) != "" {
		base.DefaultGraph = strings.TrimSpace(overrides.DefaultGraph)
	}
	if strings.TrimSpace(overrides.AuthMode) != "" {
		base.AuthMode = strings.TrimSpace(overrides.AuthMode)
	}
	if overrides.StrictGraphRef != nil {
		base.StrictGraphRef = overrides.StrictGraphRef
	}
	if overrides.DiscoverRepoGraph != nil {
		base.DiscoverRepoGraph = overrides.DiscoverRepoGraph
	}
	if overrides.DiscoverLocalGraphs != nil {
		base.DiscoverLocalGraphs = overrides.DiscoverLocalGraphs
	}
	if len(overrides.LocalGraphPaths) > 0 {
		base.LocalGraphPaths = append([]string{}, overrides.LocalGraphPaths...)
	}
	return base
}

// mergeGraphs merges graph registry overrides into the base registry.
func mergeGraphs(base core.GraphRegistry, overrides core.GraphRegistry) core.GraphRegistry {
	if len(overrides) == 0 {
		return base
	}
	if base == nil {
		base = core.GraphRegistry{}
	}
	for name, override := range overrides {
		base[name] = mergeGraphConfig(base[name], override)
	}
	return base
}

// mergeGraphConfig overlays graph config overrides onto a base config.
func mergeGraphConfig(base, overrides core.GraphConfig) core.GraphConfig {
	if strings.TrimSpace(overrides.Backend) != "" {
		base.Backend = strings.TrimSpace(overrides.Backend)
	}
	if strings.TrimSpace(overrides.Addr) != "" {
		base.Addr = strings.TrimSpace(overrides.Addr)
	}
	if strings.TrimSpace(overrides.BaseURL) != "" {
		base.BaseURL = strings.TrimSpace(overrides.BaseURL)
	}
	if strings.TrimSpace(overrides.AuthEnv) != "" {
		base.AuthEnv = strings.TrimSpace(overrides.AuthEnv)
	}
	if strings.TrimSpace(overrides.GraphDir) != "" {
		base.GraphDir = strings.TrimSpace(overrides.GraphDir)
	}
	return base
}

// mergeEnrichment merges enrichment config overrides.
func mergeEnrichment(base core.EnrichmentConfig, overrides core.EnrichmentConfig) core.EnrichmentConfig {
	if overrides.ProviderRef != "" {
		base.ProviderRef = overrides.ProviderRef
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
	if overrides.Temperature > 0 && overrides.Temperature <= 1 {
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
	return base
}

// mergeEmbedding merges embedding config overrides.
func mergeEmbedding(base core.EmbeddingConfig, overrides core.EmbeddingConfig) core.EmbeddingConfig {
	if overrides.ProviderRef != "" {
		base.ProviderRef = overrides.ProviderRef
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
	return base
}

// mergeMetadata merges runtime metadata config overrides.
func mergeMetadata(base core.MetadataConfig, overrides core.MetadataConfig) core.MetadataConfig {
	if overrides.Enabled != nil {
		value := *overrides.Enabled
		base.Enabled = &value
	}
	if strings.TrimSpace(overrides.SourceBaseURL) != "" {
		base.SourceBaseURL = strings.TrimSpace(overrides.SourceBaseURL)
	}
	if strings.TrimSpace(overrides.StructuredURL) != "" {
		base.StructuredURL = strings.TrimSpace(overrides.StructuredURL)
	}
	if strings.TrimSpace(overrides.PricingURL) != "" {
		base.PricingURL = strings.TrimSpace(overrides.PricingURL)
	}
	if strings.TrimSpace(overrides.CacheDir) != "" {
		base.CacheDir = strings.TrimSpace(overrides.CacheDir)
	}
	if overrides.RefreshTTL != 0 {
		base.RefreshTTL = overrides.RefreshTTL
	}
	if overrides.FetchTimeout != 0 {
		base.FetchTimeout = overrides.FetchTimeout
	}
	if overrides.BackgroundRefresh != nil {
		value := *overrides.BackgroundRefresh
		base.BackgroundRefresh = &value
	}
	return base
}

// mergeProviders merges provider registry overrides into the base registry.
func mergeProviders(base core.ProviderRegistry, overrides core.ProviderRegistry) core.ProviderRegistry {
	if len(overrides) == 0 {
		return base
	}
	if base == nil {
		base = core.ProviderRegistry{}
	}
	for name, override := range overrides {
		base[name] = mergeProviderConfig(base[name], override)
	}
	return base
}

// mergeProviderConfig overlays non-zero provider fields onto a base config.
func mergeProviderConfig(base, overrides core.ProviderConfig) core.ProviderConfig {
	if overrides.Driver != "" {
		base.Driver = overrides.Driver
	}
	if overrides.Type != "" {
		base.Type = overrides.Type
	}
	if overrides.APIKeyEnv != "" {
		base.APIKeyEnv = overrides.APIKeyEnv
	}
	if overrides.BaseURL != "" {
		base.BaseURL = overrides.BaseURL
	}
	if len(overrides.Headers) > 0 {
		base.Headers = overrides.Headers
	}
	if overrides.ObjectMode != "" {
		base.ObjectMode = overrides.ObjectMode
	}
	if len(overrides.ProviderOptions) > 0 {
		base.ProviderOptions = overrides.ProviderOptions
	}
	if overrides.UseResponsesAPI {
		base.UseResponsesAPI = overrides.UseResponsesAPI
	}
	if overrides.Organization != "" {
		base.Organization = overrides.Organization
	}
	if overrides.Project != "" {
		base.Project = overrides.Project
	}
	if overrides.VertexProject != "" {
		base.VertexProject = overrides.VertexProject
	}
	if overrides.VertexLocation != "" {
		base.VertexLocation = overrides.VertexLocation
	}
	if overrides.SkipAuth {
		base.SkipAuth = overrides.SkipAuth
	}
	if overrides.AzureAPIVersion != "" {
		base.AzureAPIVersion = overrides.AzureAPIVersion
	}
	if overrides.GoogleBackend != "" {
		base.GoogleBackend = overrides.GoogleBackend
	}
	if overrides.GoogleProject != "" {
		base.GoogleProject = overrides.GoogleProject
	}
	if overrides.GoogleLocation != "" {
		base.GoogleLocation = overrides.GoogleLocation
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
	if value := strings.TrimSpace(os.Getenv(logFileEnv)); value != "" {
		config.CLI.LogFile = value
	}
	if value := strings.TrimSpace(os.Getenv(summaryProviderRefEnv)); value != "" {
		config.Enrichment.ProviderRef = value
	}
	if value := strings.TrimSpace(os.Getenv(embeddingProviderRefEnv)); value != "" {
		config.Embedding.ProviderRef = value
	}
	if value := strings.TrimSpace(os.Getenv(summaryModelEnv)); value != "" {
		config.Enrichment.Model = value
	}
	if value := strings.TrimSpace(os.Getenv(embeddingModelEnv)); value != "" {
		config.Embedding.Model = value
	}
	if value := strings.TrimSpace(os.Getenv(chatProviderRefEnv)); value != "" {
		config.Chat.ProviderRef = value
	}
	if value := strings.TrimSpace(os.Getenv(chatModelEnv)); value != "" {
		config.Chat.Model = value
	}
	if value := strings.TrimSpace(os.Getenv(metadataEnabledEnv)); value != "" {
		parsed, err := parseBoolValue(value)
		if err == nil {
			config.Metadata.Enabled = boolPtr(parsed)
		}
	}
	if value := strings.TrimSpace(os.Getenv(metadataSourceBaseURLEnv)); value != "" {
		config.Metadata.SourceBaseURL = value
	}
	if value := strings.TrimSpace(os.Getenv(metadataStructuredURLEnv)); value != "" {
		config.Metadata.StructuredURL = value
	}
	if value := strings.TrimSpace(os.Getenv(metadataPricingURLEnv)); value != "" {
		config.Metadata.PricingURL = value
	}
	if value := strings.TrimSpace(os.Getenv(metadataCacheDirEnv)); value != "" {
		config.Metadata.CacheDir = value
	}
	if value := strings.TrimSpace(os.Getenv(metadataRefreshTTLEnv)); value != "" {
		if duration, err := time.ParseDuration(value); err == nil {
			config.Metadata.RefreshTTL = duration
		}
	}
	if value := strings.TrimSpace(os.Getenv(metadataFetchTimeoutEnv)); value != "" {
		if duration, err := time.ParseDuration(value); err == nil {
			config.Metadata.FetchTimeout = duration
		}
	}
	if value := strings.TrimSpace(os.Getenv(metadataBackgroundRefreshEnv)); value != "" {
		parsed, err := parseBoolValue(value)
		if err == nil {
			config.Metadata.BackgroundRefresh = boolPtr(parsed)
		}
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
	if strings.TrimSpace(options.LogFile) != "" {
		config.CLI.LogFile = strings.TrimSpace(options.LogFile)
	}
	if strings.TrimSpace(options.TempDir) != "" {
		config.Ingest.TempDir = strings.TrimSpace(options.TempDir)
	}
	if options.MCPDiscoverRepoGraph != nil {
		config.MCP.DiscoverRepoGraph = options.MCPDiscoverRepoGraph
	}
	if options.MCPDiscoverLocalGraphs != nil {
		config.MCP.DiscoverLocalGraphs = options.MCPDiscoverLocalGraphs
	}
	if len(options.MCPLocalGraphPaths) > 0 {
		config.MCP.LocalGraphPaths = append([]string{}, options.MCPLocalGraphPaths...)
	}
	return config
}
