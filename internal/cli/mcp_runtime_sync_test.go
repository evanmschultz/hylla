// Package cli wires CLI commands to application services.
package cli

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/BurntSushi/toml"
	"github.com/evanmschultz/hylla/internal/core"
)

// TestSyncCodexMCPConfig_UpdatesStableAliasAndManagedEntries verifies stable Hylla endpoints stay aligned in the per-user Codex config.
func TestSyncCodexMCPConfig_UpdatesStableAliasAndManagedEntries(t *testing.T) {
	homeDir := t.TempDir()
	t.Setenv("HOME", homeDir)
	service := newTUIService(&Runner{
		config: core.Config{
			Meta: core.ConfigMeta{
				ConfigPath: filepath.Join(homeDir, ".hylla", "config.toml"),
			},
		},
	})
	service.session.mcpInstances = []*mcpInstance{
		{
			ID:         "mcp-01",
			ListenAddr: ":8090",
			Endpoint:   "/mcp",
			errCh:      make(chan error, 1),
		},
		{
			ID:         "mcp-02",
			ListenAddr: ":8091",
			Endpoint:   "/mcp",
			errCh:      make(chan error, 1),
		},
	}

	configPath := filepath.Join(homeDir, ".codex", "config.toml")
	if err := os.MkdirAll(filepath.Dir(configPath), 0o755); err != nil {
		t.Fatalf("mkdir codex config dir: %v", err)
	}
	configBody := strings.Join([]string{
		"[mcp_servers.context7]",
		`url = "https://server.smithery.ai/@upstash/context7-mcp/mcp"`,
		"",
		"[mcp_servers.hylla]",
		`url = "http://localhost:65535/mcp"`,
		"",
		"[mcp_servers.hylla_local_stale]",
		`url = "http://localhost:65534/mcp"`,
		"",
	}, "\n")
	if err := os.WriteFile(configPath, []byte(configBody), 0o600); err != nil {
		t.Fatalf("write initial codex config: %v", err)
	}

	if err := service.syncCodexMCPConfig(); err != nil {
		t.Fatalf("syncCodexMCPConfig: %v", err)
	}

	decoded := map[string]any{}
	if _, err := toml.DecodeFile(configPath, &decoded); err != nil {
		t.Fatalf("decode synced codex config: %v", err)
	}
	servers := ensureNestedStringAnyMap(decoded, codexMCPServersKey)
	if servers == nil {
		t.Fatalf("expected mcp_servers table")
	}

	context7 := ensureNestedStringAnyMap(servers, "context7")
	if got := anyToString(context7["url"]); got != "https://server.smithery.ai/@upstash/context7-mcp/mcp" {
		t.Fatalf("context7 url = %q", got)
	}

	primary := ensureNestedStringAnyMap(servers, codexHyllaPrimaryKey)
	if got := anyToString(primary["url"]); got != "http://127.0.0.1:8090/mcp" {
		t.Fatalf("hylla primary url = %q, want %q", got, "http://127.0.0.1:8090/mcp")
	}

	if _, ok := servers[codexManagedServerKey("http://127.0.0.1:8090/mcp")]; ok {
		t.Fatalf("expected managed primary entry to be removed when it duplicates mcp_servers.hylla")
	}
	managedTwo := ensureNestedStringAnyMap(servers, codexManagedServerKey("http://127.0.0.1:8091/mcp"))
	if got := anyToString(managedTwo["url"]); got != "http://127.0.0.1:8091/mcp" {
		t.Fatalf("managed 8091 url = %q", got)
	}
	if _, ok := servers["hylla_local_stale"]; ok {
		t.Fatalf("expected stale managed entry to be removed")
	}
}

// TestSyncCodexMCPConfig_PreservesRemoteHyllaAlias verifies remote `hylla` aliases are not overwritten by stable local automation.
func TestSyncCodexMCPConfig_PreservesRemoteHyllaAlias(t *testing.T) {
	homeDir := t.TempDir()
	t.Setenv("HOME", homeDir)
	service := newTUIService(&Runner{
		config: core.Config{
			Meta: core.ConfigMeta{
				ConfigPath: filepath.Join(homeDir, ".hylla", "config.toml"),
			},
		},
	})
	service.session.mcpInstances = []*mcpInstance{
		{
			ID:         "mcp-01",
			ListenAddr: ":8090",
			Endpoint:   "/mcp",
			errCh:      make(chan error, 1),
		},
	}

	configPath := filepath.Join(homeDir, ".codex", "config.toml")
	if err := os.MkdirAll(filepath.Dir(configPath), 0o755); err != nil {
		t.Fatalf("mkdir codex config dir: %v", err)
	}
	configBody := strings.Join([]string{
		"[mcp_servers.hylla]",
		`url = "https://api.hylla.ai/mcp"`,
		"",
	}, "\n")
	if err := os.WriteFile(configPath, []byte(configBody), 0o600); err != nil {
		t.Fatalf("write initial codex config: %v", err)
	}

	if err := service.syncCodexMCPConfig(); err != nil {
		t.Fatalf("syncCodexMCPConfig: %v", err)
	}

	decoded := map[string]any{}
	if _, err := toml.DecodeFile(configPath, &decoded); err != nil {
		t.Fatalf("decode synced codex config: %v", err)
	}
	servers := ensureNestedStringAnyMap(decoded, codexMCPServersKey)
	if servers == nil {
		t.Fatalf("expected mcp_servers table")
	}

	primary := ensureNestedStringAnyMap(servers, codexHyllaPrimaryKey)
	if got := anyToString(primary["url"]); got != "https://api.hylla.ai/mcp" {
		t.Fatalf("hylla remote url changed to %q", got)
	}
	managed := ensureNestedStringAnyMap(servers, codexManagedServerKey("http://127.0.0.1:8090/mcp"))
	if got := anyToString(managed["url"]); got != "http://127.0.0.1:8090/mcp" {
		t.Fatalf("managed local url = %q", got)
	}
}

// TestSyncCodexMCPConfig_LocalRuntimeSkipsSync verifies checkout-local dev runtimes do not mutate the per-user Codex config.
func TestSyncCodexMCPConfig_LocalRuntimeSkipsSync(t *testing.T) {
	homeDir := t.TempDir()
	projectRoot := t.TempDir()
	t.Setenv("HOME", homeDir)
	service := newTUIService(&Runner{
		config: core.Config{
			Meta: core.ConfigMeta{
				ConfigPath: filepath.Join(projectRoot, ".hylla", "config.toml"),
			},
		},
	})
	service.session.mcpInstances = []*mcpInstance{
		{
			ID:         "mcp-01",
			ListenAddr: ":17389",
			Endpoint:   "/mcp",
			errCh:      make(chan error, 1),
		},
	}

	if err := service.syncCodexMCPConfig(); err != nil {
		t.Fatalf("syncCodexMCPConfig: %v", err)
	}
	configPath := filepath.Join(homeDir, ".codex", "config.toml")
	if _, err := os.Stat(configPath); !os.IsNotExist(err) {
		t.Fatalf("expected no stable codex config mutation for local runtime, stat err=%v", err)
	}
}

// TestSyncMCPRuntimeRegistry_RemovesMissingProcessEntries verifies removed in-process instances are pruned from runtime state.
func TestSyncMCPRuntimeRegistry_RemovesMissingProcessEntries(t *testing.T) {
	projectRoot := t.TempDir()
	service := newTUIService(&Runner{
		config: core.Config{
			Meta: core.ConfigMeta{
				ConfigPath: filepath.Join(projectRoot, ".hylla", "config.toml"),
			},
		},
	})
	instance := &mcpInstance{
		ID:         "mcp-01",
		ListenAddr: ":8090",
		Endpoint:   "/mcp",
		StartedAt:  nowForTest(t),
		errCh:      make(chan error, 1),
	}
	service.session.mcpInstances = []*mcpInstance{instance}

	if err := service.syncMCPRuntimeRegistry(); err != nil {
		t.Fatalf("syncMCPRuntimeRegistry: %v", err)
	}

	registryPath, err := service.mcpRuntimeRegistryPath()
	if err != nil {
		t.Fatalf("mcpRuntimeRegistryPath: %v", err)
	}
	registry, err := loadMCPRuntimeRegistry(registryPath)
	if err != nil {
		t.Fatalf("loadMCPRuntimeRegistry: %v", err)
	}
	key := mcpRuntimeRegistryKey(":8090", "/mcp")
	entry, ok := registry.Instances[key]
	if !ok {
		t.Fatalf("expected runtime entry for %s", key)
	}
	if entry.Status != "running" {
		t.Fatalf("status = %q, want %q", entry.Status, "running")
	}

	service.session.mcpInstances = nil
	if err := service.syncMCPRuntimeRegistry(); err != nil {
		t.Fatalf("syncMCPRuntimeRegistry second run: %v", err)
	}
	registry, err = loadMCPRuntimeRegistry(registryPath)
	if err != nil {
		t.Fatalf("loadMCPRuntimeRegistry second run: %v", err)
	}
	if _, ok := registry.Instances[key]; ok {
		t.Fatalf("expected runtime entry for %s to be removed after sync", key)
	}
}

// TestTUIProjectRoot_UsesConfigDirectoryWhenNotHylla verifies non-.hylla config paths scope runtime sync to the config directory.
func TestTUIProjectRoot_UsesConfigDirectoryWhenNotHylla(t *testing.T) {
	projectRoot := t.TempDir()
	configPath := filepath.Join(projectRoot, "config.toml")
	service := newTUIService(&Runner{
		config: core.Config{
			Meta: core.ConfigMeta{
				ConfigPath: configPath,
			},
		},
	})

	got, err := service.tuiProjectRoot()
	if err != nil {
		t.Fatalf("tuiProjectRoot: %v", err)
	}
	if got != projectRoot {
		t.Fatalf("tuiProjectRoot = %q, want %q", got, projectRoot)
	}
}

// TestMCPRuntimeRegistryPathForConfig_EmptyConfigUsesHyllaHome verifies runtime registry paths default to HYLLA_HOME.
func TestMCPRuntimeRegistryPathForConfig_EmptyConfigUsesHyllaHome(t *testing.T) {
	homeDir := t.TempDir()
	t.Setenv(hyllaHomeEnv, homeDir)

	got, err := mcpRuntimeRegistryPathForConfig(core.Config{})
	if err != nil {
		t.Fatalf("mcpRuntimeRegistryPathForConfig: %v", err)
	}
	want := filepath.Join(homeDir, mcpRuntimeRegistryDirName, mcpRuntimeRegistryFileName)
	if got != want {
		t.Fatalf("mcpRuntimeRegistryPathForConfig(core.Config{}) = %q, want %q", got, want)
	}
}

// TestRuntimeRegistryEntryHelpers_UpsertAndMarkStopped verifies standalone MCP entries can be written and pruned on stop.
func TestRuntimeRegistryEntryHelpers_UpsertAndMarkStopped(t *testing.T) {
	projectRoot := t.TempDir()
	config := core.Config{
		Meta: core.ConfigMeta{
			ConfigPath: filepath.Join(projectRoot, ".hylla", "config.toml"),
		},
	}
	registryPath, err := mcpRuntimeRegistryPathForConfig(config)
	if err != nil {
		t.Fatalf("mcpRuntimeRegistryPathForConfig: %v", err)
	}
	key := mcpRuntimeRegistryKey(":8090", "/mcp")
	entry := mcpRuntimeRegistryInstance{
		ID:         "mcp-cli-999",
		PID:        999,
		ListenAddr: ":8090",
		Endpoint:   "/mcp",
		GraphRefs:  []string{"local", "local"},
		Status:     "running",
		StartedAt:  nowForTest(t),
	}
	if err := upsertMCPRuntimeRegistryEntry(registryPath, key, entry); err != nil {
		t.Fatalf("upsertMCPRuntimeRegistryEntry: %v", err)
	}
	registry, err := loadMCPRuntimeRegistry(registryPath)
	if err != nil {
		t.Fatalf("loadMCPRuntimeRegistry after upsert: %v", err)
	}
	saved, ok := registry.Instances[key]
	if !ok {
		t.Fatalf("expected runtime entry for %s", key)
	}
	if saved.BaseURL != "http://127.0.0.1:8090/mcp" {
		t.Fatalf("base_url = %q, want %q", saved.BaseURL, "http://127.0.0.1:8090/mcp")
	}
	if len(saved.GraphRefs) != 1 || saved.GraphRefs[0] != "local" {
		t.Fatalf("graph_refs = %#v, want [local]", saved.GraphRefs)
	}
	if err := markMCPRuntimeRegistryStopped(registryPath, key, 999); err != nil {
		t.Fatalf("markMCPRuntimeRegistryStopped: %v", err)
	}
	registry, err = loadMCPRuntimeRegistry(registryPath)
	if err != nil {
		t.Fatalf("loadMCPRuntimeRegistry after stop: %v", err)
	}
	if _, ok := registry.Instances[key]; ok {
		t.Fatalf("expected runtime entry for %s to be removed after stop", key)
	}
}

// nowForTest returns the current time with second precision for deterministic fixture readability.
func nowForTest(t *testing.T) time.Time {
	t.Helper()
	return time.Now().UTC().Truncate(time.Second)
}
