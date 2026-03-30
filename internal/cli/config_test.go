// Package cli provides tests for config resolution precedence.
package cli

import (
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
)

// clearConfigPathEnv clears HYLLA_CONFIG in tests that rely on default path discovery.
func clearConfigPathEnv(t *testing.T) {
	t.Helper()
	t.Setenv(configPathEnv, "")
}

// TestResolveConfig_Precedence verifies CLI > env > toml > defaults precedence.
func TestResolveConfig_Precedence(t *testing.T) {
	t.Setenv("HYLLA_DGRAPH_ADDR", "env:9080")
	t.Setenv(logFileEnv, "/tmp/hylla-env.log")
	t.Setenv("HYLLA_LOG_LEVEL", "debug")
	t.Setenv(summaryProviderRefEnv, "openrouter")
	t.Setenv(embeddingProviderRefEnv, "openrouter")
	t.Setenv(summaryModelEnv, "env-summary")
	t.Setenv(embeddingModelEnv, "env-embed")
	t.Setenv(chatProviderRefEnv, "openrouter")
	t.Setenv(chatModelEnv, "env-chat")
	t.Setenv(metadataEnabledEnv, "false")
	t.Setenv(metadataSourceBaseURLEnv, "https://env.example.com/metadata")
	t.Setenv(metadataStructuredURLEnv, "https://env.example.com/metadata/structured_models.json")
	t.Setenv(metadataPricingURLEnv, "https://env.example.com/metadata/model_pricing.json")
	t.Setenv(metadataCacheDirEnv, "/tmp/hylla-metadata-cache")
	t.Setenv(metadataRefreshTTLEnv, "6h")
	t.Setenv(metadataFetchTimeoutEnv, "45s")
	t.Setenv(metadataBackgroundRefreshEnv, "false")

	dir := t.TempDir()
	configDir := filepath.Join(dir, ".hylla")
	if err := os.MkdirAll(configDir, 0o700); err != nil {
		t.Fatalf("mkdir config dir: %v", err)
	}
	configPath := filepath.Join(configDir, "config.toml")
	configBody := `
[dgraph]
addr = "toml:9080"

[cli]
log_file = "/tmp/hylla-toml.log"
log_level = "info"

[providers.openrouter]
driver = "fantasy"
type = "openrouter"
api_key_env = "OPENROUTER_API_KEY"

[providers.openai_compat]
driver = "fantasy"
type = "openai-compat"
base_url = "https://api.example.com/v1"
api_key_env = "EXAMPLE_API_KEY"

[enrichment]
provider_ref = "openai_compat"
model = "toml-summary"

[embedding]
provider_ref = "openai_compat"
model = "toml-embed"

[chat]
provider_ref = "openai_compat"
model = "toml-chat"
max_tokens = 16384
planner_max_steps = 24
planner_max_tool_calls = 3
planner_no_progress_limit = 2

[metadata]
enabled = true
source_base_url = "https://toml.example.com/metadata"
structured_url = "https://toml.example.com/metadata/structured_models.json"
pricing_url = "https://toml.example.com/metadata/model_pricing.json"
cache_dir = "/tmp/hylla-metadata-toml"
refresh_ttl = "12h"
fetch_timeout = "15s"
background_refresh = true

[lsp]
cache_dir = "/tmp/hylla-cache"
debug_logging = true
timeout = "2m"
`
	if err := os.WriteFile(configPath, []byte(configBody), 0o600); err != nil {
		t.Fatalf("write config: %v", err)
	}

	options := GlobalOptions{
		ConfigPath: configPath,
		LogFile:    "/tmp/hylla-cli.log",
		LogLevel:   "warn",
		DgraphAddr: "cli:9080",
	}

	config, err := ResolveConfig(options)
	if err != nil {
		t.Fatalf("resolve config: %v", err)
	}

	if config.Dgraph.Addr != "cli:9080" {
		t.Fatalf("expected CLI dgraph addr, got %q", config.Dgraph.Addr)
	}
	if config.CLI.LogLevel != "warn" {
		t.Fatalf("expected CLI log level, got %q", config.CLI.LogLevel)
	}
	if config.CLI.LogFile != "/tmp/hylla-cli.log" {
		t.Fatalf("expected CLI log file, got %q", config.CLI.LogFile)
	}
	if config.Enrichment.ProviderRef != "openrouter" {
		t.Fatalf("expected env summary provider_ref, got %q", config.Enrichment.ProviderRef)
	}
	if config.Enrichment.Model != "env-summary" {
		t.Fatalf("expected env summary model, got %q", config.Enrichment.Model)
	}
	if config.Embedding.Model != "env-embed" {
		t.Fatalf("expected env embed model, got %q", config.Embedding.Model)
	}
	if config.Embedding.ProviderRef != "openrouter" {
		t.Fatalf("expected env embedding provider_ref, got %q", config.Embedding.ProviderRef)
	}
	if config.Chat.ProviderRef != "openrouter" {
		t.Fatalf("expected env chat provider_ref, got %q", config.Chat.ProviderRef)
	}
	if config.Chat.Model != "env-chat" {
		t.Fatalf("expected env chat model, got %q", config.Chat.Model)
	}
	if config.Chat.MaxTokens != 16384 {
		t.Fatalf("expected chat max_tokens from TOML, got %d", config.Chat.MaxTokens)
	}
	if config.Chat.PlannerMaxSteps != 24 {
		t.Fatalf("expected chat planner_max_steps from TOML, got %d", config.Chat.PlannerMaxSteps)
	}
	if config.Chat.PlannerMaxToolCalls != 3 {
		t.Fatalf("expected chat planner_max_tool_calls from TOML, got %d", config.Chat.PlannerMaxToolCalls)
	}
	if config.Chat.PlannerNoProgressLimit != 2 {
		t.Fatalf("expected chat planner_no_progress_limit from TOML, got %d", config.Chat.PlannerNoProgressLimit)
	}
	if config.Providers["openrouter"].Driver != "fantasy" {
		t.Fatalf("expected provider registry to load, got %q", config.Providers["openrouter"].Driver)
	}
	if config.LSP.CacheDir != "/tmp/hylla-cache" {
		t.Fatalf("expected LSP cache dir, got %q", config.LSP.CacheDir)
	}
	if !config.LSP.DebugLogging {
		t.Fatalf("expected LSP debug logging enabled")
	}
	if config.LSP.Timeout != 2*time.Minute {
		t.Fatalf("expected LSP timeout 2m, got %s", config.LSP.Timeout)
	}
	if config.Metadata.Enabled == nil || *config.Metadata.Enabled {
		t.Fatalf("expected metadata enabled env override to be false")
	}
	if config.Metadata.SourceBaseURL != "https://env.example.com/metadata" {
		t.Fatalf("expected metadata source_base_url env override, got %q", config.Metadata.SourceBaseURL)
	}
	if config.Metadata.StructuredURL != "https://env.example.com/metadata/structured_models.json" {
		t.Fatalf("expected metadata structured_url env override, got %q", config.Metadata.StructuredURL)
	}
	if config.Metadata.PricingURL != "https://env.example.com/metadata/model_pricing.json" {
		t.Fatalf("expected metadata pricing_url env override, got %q", config.Metadata.PricingURL)
	}
	if config.Metadata.CacheDir != "/tmp/hylla-metadata-cache" {
		t.Fatalf("expected metadata cache_dir env override, got %q", config.Metadata.CacheDir)
	}
	if config.Metadata.RefreshTTL != 6*time.Hour {
		t.Fatalf("expected metadata refresh_ttl env override, got %s", config.Metadata.RefreshTTL)
	}
	if config.Metadata.FetchTimeout != 45*time.Second {
		t.Fatalf("expected metadata fetch_timeout env override, got %s", config.Metadata.FetchTimeout)
	}
	if config.Metadata.BackgroundRefresh == nil || *config.Metadata.BackgroundRefresh {
		t.Fatalf("expected metadata background_refresh env override to be false")
	}
}

// TestResolveConfig_EnvFile verifies .hylla/.env is loaded as a fallback.
func TestResolveConfig_EnvFile(t *testing.T) {
	clearConfigPathEnv(t)

	dir := t.TempDir()
	t.Setenv(hyllaHomeEnv, dir)
	t.Cleanup(func() {
		_ = os.Unsetenv(summaryModelEnv)
	})
	envPath := filepath.Join(dir, ".env")
	if err := os.WriteFile(envPath, []byte("HYLLA_SUMMARY_MODEL=envfile-summary\n"), 0o600); err != nil {
		t.Fatalf("write env file: %v", err)
	}
	config, err := ResolveConfig(GlobalOptions{})
	if err != nil {
		t.Fatalf("resolve config: %v", err)
	}
	if config.Enrichment.Model != "envfile-summary" {
		t.Fatalf("expected envfile summary model, got %q", config.Enrichment.Model)
	}
}

// TestResolveConfig_EnvFile_RespectsOS verifies OS env overrides .env.
func TestResolveConfig_EnvFile_RespectsOS(t *testing.T) {
	clearConfigPathEnv(t)

	dir := t.TempDir()
	t.Setenv(hyllaHomeEnv, dir)
	t.Setenv(summaryModelEnv, "os-summary")
	envPath := filepath.Join(dir, ".env")
	if err := os.WriteFile(envPath, []byte("HYLLA_SUMMARY_MODEL=envfile-summary\n"), 0o600); err != nil {
		t.Fatalf("write env file: %v", err)
	}
	config, err := ResolveConfig(GlobalOptions{})
	if err != nil {
		t.Fatalf("resolve config: %v", err)
	}
	if config.Enrichment.Model != "os-summary" {
		t.Fatalf("expected os summary model, got %q", config.Enrichment.Model)
	}
}

// TestResolveConfig_DefaultLogFile_RepoRoot verifies repo-local default logging when running from source.
func TestResolveConfig_DefaultLogFile_RepoRoot(t *testing.T) {
	clearConfigPathEnv(t)

	dir := t.TempDir()
	if err := os.WriteFile(filepath.Join(dir, "go.mod"), []byte("module github.com/evanmschultz/hylla\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	subdir := filepath.Join(dir, "internal", "cli")
	if err := os.MkdirAll(subdir, 0o755); err != nil {
		t.Fatalf("mkdir subdir: %v", err)
	}
	originalDir, err := os.Getwd()
	if err != nil {
		t.Fatalf("getwd: %v", err)
	}
	if err := os.Chdir(subdir); err != nil {
		t.Fatalf("chdir: %v", err)
	}
	t.Cleanup(func() { _ = os.Chdir(originalDir) })

	t.Setenv("XDG_CONFIG_HOME", filepath.Join(dir, "xdg"))
	t.Setenv(logFileEnv, "")

	config, err := ResolveConfig(GlobalOptions{})
	if err != nil {
		t.Fatalf("resolve config: %v", err)
	}
	if realDir, err := filepath.EvalSymlinks(dir); err == nil {
		dir = realDir
	}
	want := filepath.Join(dir, ".hylla", "logs", "hylla.log")
	if config.CLI.LogFile != want {
		t.Fatalf("log file = %q, want %q", config.CLI.LogFile, want)
	}
}

// TestResolveConfig_DefaultLogFile_UserConfig verifies installed default logging path when not in repo source.
func TestResolveConfig_DefaultLogFile_UserConfig(t *testing.T) {
	clearConfigPathEnv(t)

	dir := t.TempDir()
	workingDir := filepath.Join(dir, "workspace")
	if err := os.MkdirAll(workingDir, 0o755); err != nil {
		t.Fatalf("mkdir workspace: %v", err)
	}
	originalDir, err := os.Getwd()
	if err != nil {
		t.Fatalf("getwd: %v", err)
	}
	if err := os.Chdir(workingDir); err != nil {
		t.Fatalf("chdir: %v", err)
	}
	t.Cleanup(func() { _ = os.Chdir(originalDir) })

	xdgConfigHome := filepath.Join(dir, "xdg-config")
	t.Setenv("XDG_CONFIG_HOME", xdgConfigHome)
	t.Setenv(logFileEnv, "")

	config, err := ResolveConfig(GlobalOptions{})
	if err != nil {
		t.Fatalf("resolve config: %v", err)
	}
	configHome, err := os.UserConfigDir()
	if err != nil {
		t.Fatalf("user config dir: %v", err)
	}
	want := filepath.Join(configHome, "hylla", "logs", "hylla.log")
	if config.CLI.LogFile != want {
		t.Fatalf("log file = %q, want %q", config.CLI.LogFile, want)
	}
}

// TestLoadConfigFile_BlocksAPIKey ensures API keys are rejected in TOML.
func TestLoadConfigFile_BlocksAPIKey(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	configPath := filepath.Join(dir, "config.toml")
	configBody := `
[providers.openai]
driver = "fantasy"
type = "openai"
api_key = "sk-not-allowed"
`
	if err := os.WriteFile(configPath, []byte(configBody), 0o600); err != nil {
		t.Fatalf("write config: %v", err)
	}
	if _, err := ResolveConfig(GlobalOptions{ConfigPath: configPath}); err == nil {
		t.Fatalf("expected API key validation error")
	}
}

// TestLoadConfigFile_BlocksInvalidAPIKeyEnv ensures api_key_env is validated.
func TestLoadConfigFile_BlocksInvalidAPIKeyEnv(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	configPath := filepath.Join(dir, "config.toml")
	configBody := `
[providers.openai]
driver = "fantasy"
type = "openai"
api_key_env = "sk-not-allowed"
`
	if err := os.WriteFile(configPath, []byte(configBody), 0o600); err != nil {
		t.Fatalf("write config: %v", err)
	}
	if _, err := ResolveConfig(GlobalOptions{ConfigPath: configPath}); err == nil {
		t.Fatalf("expected api_key_env validation error")
	}
}

// TestResolveConfig_ConfigPath verifies config path metadata is populated.
func TestResolveConfig_ConfigPath(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	configDir := filepath.Join(dir, ".hylla")
	if err := os.MkdirAll(configDir, 0o700); err != nil {
		t.Fatalf("mkdir config dir: %v", err)
	}
	configPath := filepath.Join(configDir, "config.toml")
	if err := os.WriteFile(configPath, []byte("[cli]\nlog_level = \"info\"\n"), 0o600); err != nil {
		t.Fatalf("write config: %v", err)
	}
	config, err := ResolveConfig(GlobalOptions{ConfigPath: configPath})
	if err != nil {
		t.Fatalf("resolve config: %v", err)
	}
	if config.Meta.ConfigPath != configPath {
		t.Fatalf("expected config_path %q, got %q", configPath, config.Meta.ConfigPath)
	}
}

// TestLoadConfigFile_EnvPath verifies config loading via HYLLA_CONFIG.
func TestLoadConfigFile_EnvPath(t *testing.T) {
	dir := t.TempDir()
	configDir := filepath.Join(dir, ".hylla")
	if err := os.MkdirAll(configDir, 0o700); err != nil {
		t.Fatalf("mkdir config dir: %v", err)
	}
	configPath := filepath.Join(configDir, "config.toml")
	if err := os.WriteFile(configPath, []byte("[cli]\nlog_level = \"debug\"\n"), 0o600); err != nil {
		t.Fatalf("write config: %v", err)
	}
	t.Setenv(configPathEnv, configPath)

	config, err := loadConfigFile("")
	if err != nil {
		t.Fatalf("load config file: %v", err)
	}
	if config.CLI.LogLevel != "debug" {
		t.Fatalf("expected log level debug, got %q", config.CLI.LogLevel)
	}
}

// TestLoadConfigFile_DefaultLocal verifies .hylla/config.toml detection.
func TestLoadConfigFile_DefaultLocal(t *testing.T) {
	clearConfigPathEnv(t)

	dir := t.TempDir()
	configDir := filepath.Join(dir, ".hylla")
	if err := os.MkdirAll(configDir, 0o700); err != nil {
		t.Fatalf("mkdir config dir: %v", err)
	}
	if err := os.WriteFile(filepath.Join(configDir, "config.toml"), []byte("[cli]\nlog_level = \"info\"\n"), 0o600); err != nil {
		t.Fatalf("write config: %v", err)
	}
	originalDir, err := os.Getwd()
	if err != nil {
		t.Fatalf("get cwd: %v", err)
	}
	if err := os.Chdir(dir); err != nil {
		t.Fatalf("chdir: %v", err)
	}
	t.Cleanup(func() { _ = os.Chdir(originalDir) })

	config, err := loadConfigFile("")
	if err != nil {
		t.Fatalf("load config file: %v", err)
	}
	if config.CLI.LogLevel != "info" {
		t.Fatalf("expected log level info, got %q", config.CLI.LogLevel)
	}
}

// TestLoadConfigFile_EnvPathRelativeParent verifies relative HYLLA_CONFIG resolves via parent search.
func TestLoadConfigFile_EnvPathRelativeParent(t *testing.T) {
	root := t.TempDir()
	configDir := filepath.Join(root, ".hylla")
	if err := os.MkdirAll(configDir, 0o700); err != nil {
		t.Fatalf("mkdir config dir: %v", err)
	}
	configPath := filepath.Join(configDir, "config.toml")
	if err := os.WriteFile(configPath, []byte("[cli]\nlog_level = \"warn\"\n"), 0o600); err != nil {
		t.Fatalf("write config: %v", err)
	}
	child := filepath.Join(root, "child")
	if err := os.MkdirAll(child, 0o700); err != nil {
		t.Fatalf("mkdir: %v", err)
	}
	originalDir, err := os.Getwd()
	if err != nil {
		t.Fatalf("get cwd: %v", err)
	}
	if err := os.Chdir(child); err != nil {
		t.Fatalf("chdir: %v", err)
	}
	t.Cleanup(func() { _ = os.Chdir(originalDir) })
	t.Setenv(configPathEnv, filepath.Join(".hylla", "config.toml"))

	config, err := loadConfigFile("")
	if err != nil {
		t.Fatalf("load config file: %v", err)
	}
	if config.CLI.LogLevel != "warn" {
		t.Fatalf("expected log level warn, got %q", config.CLI.LogLevel)
	}
}

// TestLoadConfigFile_GlobalXDG verifies XDG global config detection.
func TestLoadConfigFile_GlobalXDG(t *testing.T) {
	dir := t.TempDir()
	t.Setenv("XDG_CONFIG_HOME", dir)
	t.Setenv(configPathEnv, "")
	configDir := filepath.Join(dir, "hylla")
	if err := os.MkdirAll(configDir, 0o700); err != nil {
		t.Fatalf("mkdir config dir: %v", err)
	}
	configPath := filepath.Join(configDir, "config.toml")
	if err := os.WriteFile(configPath, []byte("[cli]\nlog_level = \"error\"\n"), 0o600); err != nil {
		t.Fatalf("write config: %v", err)
	}
	originalDir, err := os.Getwd()
	if err != nil {
		t.Fatalf("get cwd: %v", err)
	}
	other := filepath.Join(dir, "other")
	if err := os.MkdirAll(other, 0o700); err != nil {
		t.Fatalf("mkdir other: %v", err)
	}
	if err := os.Chdir(other); err != nil {
		t.Fatalf("chdir: %v", err)
	}
	t.Cleanup(func() { _ = os.Chdir(originalDir) })

	config, err := loadConfigFile("")
	if err != nil {
		t.Fatalf("load config file: %v", err)
	}
	if config.CLI.LogLevel != "error" {
		t.Fatalf("expected global log level error, got %q", config.CLI.LogLevel)
	}
}

// TestMergeProviderConfig_Overrides verifies provider override merging.
func TestMergeProviderConfig_Overrides(t *testing.T) {
	t.Parallel()
	base := core.ProviderConfig{Type: providerTypeOpenAI}
	overrides := core.ProviderConfig{
		Driver:          providerDriverFantasy,
		Type:            providerTypeOpenAICompat,
		APIKeyEnv:       "API_KEY",
		BaseURL:         "https://example.com",
		Headers:         map[string]string{"X-Test": "1"},
		ObjectMode:      "tool",
		ProviderOptions: map[string]any{"user": "hylla"},
		UseResponsesAPI: true,
		Organization:    "org",
		Project:         "proj",
		VertexProject:   "vp",
		VertexLocation:  "loc",
		SkipAuth:        true,
		AzureAPIVersion: "2025-01-01-preview",
		GoogleBackend:   "vertex",
		GoogleProject:   "gp",
		GoogleLocation:  "gl",
	}
	merged := mergeProviderConfig(base, overrides)
	if merged.Type != providerTypeOpenAICompat {
		t.Fatalf("expected type override, got %q", merged.Type)
	}
	if merged.APIKeyEnv != "API_KEY" || merged.BaseURL == "" || merged.ObjectMode == "" {
		t.Fatalf("expected provider overrides to apply")
	}
}

// TestMergeConfig_EnrichmentEmbedding verifies enrichment and embedding merges.
func TestMergeConfig_EnrichmentEmbedding(t *testing.T) {
	t.Parallel()
	base := core.Config{}
	overrides := core.Config{
		Enrichment: core.EnrichmentConfig{
			ProviderRef: "summary",
			Model:       "model",
			MaxTokens:   10,
			Temperature: 0.3,
			Timeout:     5,
			RetryMax:    1,
			BudgetCalls: 9,
		},
		Embedding: core.EmbeddingConfig{
			ProviderRef:  "embed",
			Model:        "embed-model",
			Dimensions:   32,
			Timeout:      7,
			RetryMax:     2,
			BudgetCalls:  3,
			BudgetInputs: 100,
		},
	}
	merged := mergeConfig(base, overrides)
	if merged.Enrichment.ProviderRef != "summary" || merged.Embedding.ProviderRef != "embed" {
		t.Fatalf("expected provider refs to merge")
	}
	if merged.Enrichment.MaxTokens != 10 || merged.Embedding.Dimensions != 32 {
		t.Fatalf("expected enrichment/embedding overrides to merge")
	}
}

// TestMergeConfig_MCPGraphs verifies MCP and graph registry merging.
func TestMergeConfig_MCPGraphs(t *testing.T) {
	t.Parallel()
	base := core.Config{}
	strict := true
	discoverRepo := false
	discoverLocal := true
	overrides := core.Config{
		MCP: core.MCPConfig{
			DefaultGraph:        "remote",
			StrictGraphRef:      &strict,
			DiscoverRepoGraph:   &discoverRepo,
			DiscoverLocalGraphs: &discoverLocal,
			LocalGraphPaths:     []string{"/tmp/repo-a"},
		},
		Graphs: core.GraphRegistry{
			"local":  {Backend: "dgraph", Addr: "localhost:9080", GraphDir: "/tmp/graph"},
			"remote": {Backend: "hylla", BaseURL: "https://api.example.com", AuthEnv: "HYLLA_API_KEY"},
		},
		Ingest: core.IngestConfig{
			EnrichmentMode: core.EnrichmentModeEmbeddingsOnly,
			TempDir:        "/tmp/hylla",
		},
	}
	merged := mergeConfig(base, overrides)
	if merged.MCP.DefaultGraph != "remote" {
		t.Fatalf("expected MCP default graph override")
	}
	if merged.MCP.StrictGraphRef == nil || !*merged.MCP.StrictGraphRef {
		t.Fatalf("expected strict graph ref override")
	}
	if merged.MCP.DiscoverRepoGraph == nil || *merged.MCP.DiscoverRepoGraph {
		t.Fatalf("expected discover_repo_graph override")
	}
	if merged.MCP.DiscoverLocalGraphs == nil || !*merged.MCP.DiscoverLocalGraphs {
		t.Fatalf("expected discover_local_graphs override")
	}
	if len(merged.MCP.LocalGraphPaths) != 1 {
		t.Fatalf("expected local graph paths override")
	}
	if len(merged.Graphs) != 2 {
		t.Fatalf("expected graph registry to merge")
	}
	if merged.Graphs["local"].GraphDir == "" {
		t.Fatalf("expected graph_dir override")
	}
	if merged.Ingest.EnrichmentMode != core.EnrichmentModeEmbeddingsOnly {
		t.Fatalf("expected enrichment_mode override")
	}
	if merged.Ingest.TempDir != "/tmp/hylla" {
		t.Fatalf("expected temp_dir override")
	}
}

// TestMergeConfig_TUIPlannerProgress verifies TUI planner progress overrides merge correctly.
func TestMergeConfig_TUIPlannerProgress(t *testing.T) {
	t.Parallel()
	base := core.DefaultConfig()
	disabled := false
	overrides := core.Config{
		TUI: core.TUIConfig{
			ShowPlannerProgress: &disabled,
		},
	}
	merged := mergeConfig(base, overrides)
	if merged.TUI.ShowPlannerProgress == nil {
		t.Fatalf("expected show_planner_progress override pointer")
	}
	if merged.TUI.PlannerProgressVisible() {
		t.Fatalf("expected planner progress visibility override false")
	}
}

// TestApplyGlobalOverrides_MCP verifies CLI MCP overrides are applied.
func TestApplyGlobalOverrides_MCP(t *testing.T) {
	t.Parallel()
	config := core.DefaultConfig()
	repo := false
	local := true
	options := GlobalOptions{
		MCPDiscoverRepoGraph:   &repo,
		MCPDiscoverLocalGraphs: &local,
		MCPLocalGraphPaths:     []string{"/tmp/repo-a"},
		TempDir:                "/tmp/hylla",
	}
	updated := applyGlobalOverrides(config, options)
	if updated.MCP.DiscoverRepoGraph == nil || *updated.MCP.DiscoverRepoGraph {
		t.Fatalf("expected discover_repo_graph=false override")
	}
	if updated.MCP.DiscoverLocalGraphs == nil || !*updated.MCP.DiscoverLocalGraphs {
		t.Fatalf("expected discover_local_graphs=true override")
	}
	if len(updated.MCP.LocalGraphPaths) != 1 {
		t.Fatalf("expected local graph paths override")
	}
	if updated.Ingest.TempDir != "/tmp/hylla" {
		t.Fatalf("expected temp dir override")
	}
}
