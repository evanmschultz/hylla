// Package cli wires CLI commands to application services.
package cli

import (
	"bytes"
	"encoding/json"
	"fmt"
	"net/url"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"time"

	"github.com/BurntSushi/toml"
	"github.com/evanmschultz/hylla/internal/core"
)

const (
	// mcpRuntimeRegistryVersion is the on-disk schema version for MCP runtime state.
	mcpRuntimeRegistryVersion = 1
	// mcpRuntimeRegistryDirName is the runtime subdirectory under .hylla.
	mcpRuntimeRegistryDirName = "runtime"
	// mcpRuntimeRegistryFileName is the MCP instance registry filename.
	mcpRuntimeRegistryFileName = "mcp_instances.json"
	// codexConfigDirName is the project-local Codex config directory.
	codexConfigDirName = ".codex"
	// codexConfigFileName is the project-local Codex config filename.
	codexConfigFileName = "config.toml"
	// codexMCPServersKey is the top-level Codex MCP servers table key.
	codexMCPServersKey = "mcp_servers"
	// codexHyllaPrimaryKey is the conventional primary local Hylla MCP server key.
	codexHyllaPrimaryKey = "hylla"
	// codexHyllaManagedPrefix marks locally managed per-endpoint Hylla Codex entries.
	codexHyllaManagedPrefix = "hylla_local_"
)

// mcpRuntimeRegistry stores MCP runtime state for local diagnostics and endpoint alignment.
type mcpRuntimeRegistry struct {
	Version   int                                   `json:"version"`
	UpdatedAt time.Time                             `json:"updated_at"`
	Instances map[string]mcpRuntimeRegistryInstance `json:"instances"`
}

// mcpRuntimeRegistryInstance captures one MCP endpoint runtime state entry.
type mcpRuntimeRegistryInstance struct {
	ID         string    `json:"id"`
	PID        int       `json:"pid"`
	ListenAddr string    `json:"listen_addr"`
	Endpoint   string    `json:"endpoint"`
	BaseURL    string    `json:"base_url"`
	GraphRefs  []string  `json:"graph_refs"`
	Status     string    `json:"status"`
	StartedAt  time.Time `json:"started_at"`
	UpdatedAt  time.Time `json:"updated_at"`
}

// syncMCPRuntimeAndClientConfig updates local runtime state and Codex endpoint mappings.
func (s *tuiService) syncMCPRuntimeAndClientConfig() {
	if s == nil {
		return
	}
	if err := s.syncMCPRuntimeRegistry(); err != nil {
		s.logWarn("tui mcp runtime registry sync failed", "err", err)
	}
	if err := s.syncCodexMCPConfig(); err != nil {
		s.logWarn("tui codex mcp config sync failed", "err", err)
	}
}

// syncMCPRuntimeRegistry persists the current TUI MCP instance view to runtime state.
func (s *tuiService) syncMCPRuntimeRegistry() error {
	if s == nil || s.session == nil {
		return nil
	}
	registryPath, err := s.mcpRuntimeRegistryPath()
	if err != nil {
		return err
	}
	registry, err := loadMCPRuntimeRegistry(registryPath)
	if err != nil {
		return err
	}
	now := time.Now().UTC()
	if registry.Instances == nil {
		registry.Instances = map[string]mcpRuntimeRegistryInstance{}
	}
	registry.Version = mcpRuntimeRegistryVersion
	registry.UpdatedAt = now

	activeKeys := map[string]struct{}{}
	for _, instance := range s.session.mcpInstances {
		if instance == nil || instance.isExternallyManaged() {
			continue
		}
		key := mcpRuntimeRegistryKey(instance.ListenAddr, instance.Endpoint)
		activeKeys[key] = struct{}{}
		pid := instance.PID
		if pid <= 0 {
			pid = os.Getpid()
		}
		registry.Instances[key] = mcpRuntimeRegistryInstance{
			ID:         strings.TrimSpace(instance.ID),
			PID:        pid,
			ListenAddr: normalizedMCPListenAddr(instance.ListenAddr),
			Endpoint:   normalizedMCPEndpoint(instance.Endpoint),
			BaseURL:    mcpBaseURL(instance.ListenAddr, instance.Endpoint),
			GraphRefs:  append([]string{}, dedupeStringList(instance.Options.GraphRefs)...),
			Status:     instance.status(),
			StartedAt:  instance.StartedAt.UTC(),
			UpdatedAt:  now,
		}
	}

	// Prune entries that are no longer running, including in-process entries
	// that disappeared from active session state.
	for key, entry := range registry.Instances {
		status := strings.TrimSpace(strings.ToLower(entry.Status))
		if status != "" && status != "running" {
			delete(registry.Instances, key)
			continue
		}
		if entry.PID != os.Getpid() {
			continue
		}
		if _, ok := activeKeys[key]; ok {
			continue
		}
		delete(registry.Instances, key)
	}

	raw, err := json.MarshalIndent(registry, "", "  ")
	if err != nil {
		return fmt.Errorf("marshal mcp runtime registry: %w", err)
	}
	return writeFileAtomic(registryPath, append(raw, '\n'), 0o600)
}

// syncCodexMCPConfig updates project-local Codex MCP entries to mirror active local Hylla MCP endpoints.
func (s *tuiService) syncCodexMCPConfig() error {
	if s == nil || s.session == nil {
		return nil
	}
	configPath, err := s.codexConfigPath()
	if err != nil {
		return err
	}

	doc, err := loadTOMLDocument(configPath)
	if err != nil {
		return err
	}
	servers := ensureNestedStringAnyMap(doc, codexMCPServersKey)
	if servers == nil {
		return fmt.Errorf("codex config mcp_servers table is invalid")
	}

	managedKeys := map[string]struct{}{}
	runningInstances := runningMCPInstancesForSync(s.session.mcpInstances)
	for _, instance := range runningInstances {
		baseURL := mcpBaseURL(instance.ListenAddr, instance.Endpoint)
		key := codexManagedServerKey(baseURL)
		entry := ensureNestedStringAnyMap(servers, key)
		if entry == nil {
			entry = map[string]any{}
			servers[key] = entry
		}
		entry["url"] = baseURL
		managedKeys[key] = struct{}{}
	}

	for _, key := range sortedMapKeys(servers) {
		if !strings.HasPrefix(key, codexHyllaManagedPrefix) {
			continue
		}
		if _, ok := managedKeys[key]; ok {
			continue
		}
		delete(servers, key)
	}

	if len(runningInstances) > 0 {
		primary := choosePrimaryMCPInstanceURL(runningInstances)
		if primary != "" {
			primaryEntry := ensureNestedStringAnyMap(servers, codexHyllaPrimaryKey)
			if primaryEntry == nil {
				primaryEntry = map[string]any{}
				servers[codexHyllaPrimaryKey] = primaryEntry
			}
			currentURL := strings.TrimSpace(anyToString(primaryEntry["url"]))
			if currentURL == "" || isLocalMCPURL(currentURL) {
				primaryEntry["url"] = primary
			}
			dropRedundantPrimaryManagedEntry(servers, managedKeys, anyToString(primaryEntry["url"]))
		}
	}

	raw, err := encodeTOMLDocument(doc)
	if err != nil {
		return err
	}
	if len(raw) == 0 {
		return nil
	}
	return writeFileAtomic(configPath, raw, 0o600)
}

// dropRedundantPrimaryManagedEntry removes a managed local key that duplicates the primary `hylla` URL.
func dropRedundantPrimaryManagedEntry(servers map[string]any, managedKeys map[string]struct{}, primaryURL string) {
	primaryURL = strings.TrimSpace(primaryURL)
	if primaryURL == "" || !isLocalMCPURL(primaryURL) {
		return
	}
	duplicateKey := codexManagedServerKey(primaryURL)
	if _, ok := managedKeys[duplicateKey]; !ok {
		return
	}
	delete(managedKeys, duplicateKey)
	delete(servers, duplicateKey)
}

// runningMCPInstancesForSync returns running instances sorted for deterministic config updates.
func runningMCPInstancesForSync(instances []*mcpInstance) []*mcpInstance {
	running := make([]*mcpInstance, 0, len(instances))
	for _, instance := range instances {
		if instance == nil || instance.isStopped() {
			continue
		}
		running = append(running, instance)
	}
	sort.Slice(running, func(i, j int) bool {
		left := mcpBaseURL(running[i].ListenAddr, running[i].Endpoint)
		right := mcpBaseURL(running[j].ListenAddr, running[j].Endpoint)
		if left != right {
			return left < right
		}
		return strings.TrimSpace(running[i].ID) < strings.TrimSpace(running[j].ID)
	})
	return running
}

// choosePrimaryMCPInstanceURL selects the primary local endpoint for the `hylla` Codex alias.
func choosePrimaryMCPInstanceURL(instances []*mcpInstance) string {
	if len(instances) == 0 {
		return ""
	}
	for _, instance := range instances {
		if instance == nil {
			continue
		}
		if normalizedMCPListenAddr(instance.ListenAddr) == defaultMCPListenAddr && normalizedMCPEndpoint(instance.Endpoint) == "/mcp" {
			return mcpBaseURL(instance.ListenAddr, instance.Endpoint)
		}
	}
	return mcpBaseURL(instances[0].ListenAddr, instances[0].Endpoint)
}

// mcpRuntimeRegistryKey builds a deterministic key for one MCP endpoint.
func mcpRuntimeRegistryKey(listenAddr string, endpoint string) string {
	return mcpBaseURL(listenAddr, endpoint)
}

// codexManagedServerKey builds a deterministic key for one managed local Codex MCP entry.
func codexManagedServerKey(baseURL string) string {
	parsed, err := url.Parse(strings.TrimSpace(baseURL))
	if err != nil {
		return codexHyllaManagedPrefix + sanitizeCodexKeySegment(baseURL)
	}
	host := normalizeLoopbackHost(strings.ToLower(strings.TrimSpace(parsed.Hostname())))
	if host == "" {
		host = "localhost"
	}
	port := strings.TrimSpace(parsed.Port())
	if port == "" {
		if strings.EqualFold(parsed.Scheme, "https") {
			port = "443"
		} else {
			port = "80"
		}
	}
	path := "/" + strings.TrimLeft(strings.TrimSpace(parsed.Path), "/")
	if path == "/" {
		path = "/mcp"
	}
	return codexHyllaManagedPrefix + sanitizeCodexKeySegment(host+"_"+port+"_"+path)
}

// sanitizeCodexKeySegment makes an arbitrary string safe for bare TOML keys.
func sanitizeCodexKeySegment(value string) string {
	value = strings.TrimSpace(strings.ToLower(value))
	if value == "" {
		return "default"
	}
	builder := strings.Builder{}
	lastUnderscore := false
	for _, r := range value {
		allowed := (r >= 'a' && r <= 'z') || (r >= '0' && r <= '9') || r == '_'
		if allowed {
			builder.WriteRune(r)
			lastUnderscore = false
			continue
		}
		if !lastUnderscore {
			builder.WriteRune('_')
			lastUnderscore = true
		}
	}
	out := strings.Trim(builder.String(), "_")
	if out == "" {
		return "default"
	}
	return out
}

// isLocalMCPURL reports whether an MCP URL points to a local loopback host.
func isLocalMCPURL(raw string) bool {
	parsed, err := url.Parse(strings.TrimSpace(raw))
	if err != nil {
		return false
	}
	host := normalizeLoopbackHost(strings.ToLower(strings.TrimSpace(parsed.Hostname())))
	return host == "localhost"
}

// loadMCPRuntimeRegistry reads the runtime registry from disk, returning an empty registry when absent.
func loadMCPRuntimeRegistry(path string) (mcpRuntimeRegistry, error) {
	registry := mcpRuntimeRegistry{
		Version:   mcpRuntimeRegistryVersion,
		UpdatedAt: time.Now().UTC(),
		Instances: map[string]mcpRuntimeRegistryInstance{},
	}
	if !fileExists(path) {
		return registry, nil
	}
	raw, err := os.ReadFile(path)
	if err != nil {
		return mcpRuntimeRegistry{}, fmt.Errorf("read mcp runtime registry: %w", err)
	}
	if len(bytes.TrimSpace(raw)) == 0 {
		return registry, nil
	}
	if err := json.Unmarshal(raw, &registry); err != nil {
		return mcpRuntimeRegistry{}, fmt.Errorf("decode mcp runtime registry: %w", err)
	}
	if registry.Instances == nil {
		registry.Instances = map[string]mcpRuntimeRegistryInstance{}
	}
	if registry.Version <= 0 {
		registry.Version = mcpRuntimeRegistryVersion
	}
	return registry, nil
}

// upsertMCPRuntimeRegistryEntry creates or replaces one runtime registry entry.
func upsertMCPRuntimeRegistryEntry(path string, key string, entry mcpRuntimeRegistryInstance) error {
	path = strings.TrimSpace(path)
	key = strings.TrimSpace(key)
	if path == "" {
		return fmt.Errorf("runtime registry path is empty")
	}
	if key == "" {
		return fmt.Errorf("runtime registry key is empty")
	}
	registry, err := loadMCPRuntimeRegistry(path)
	if err != nil {
		return err
	}
	now := time.Now().UTC()
	if registry.Instances == nil {
		registry.Instances = map[string]mcpRuntimeRegistryInstance{}
	}
	registry.Version = mcpRuntimeRegistryVersion
	registry.UpdatedAt = now
	entry.ID = strings.TrimSpace(entry.ID)
	entry.ListenAddr = normalizedMCPListenAddr(entry.ListenAddr)
	entry.Endpoint = normalizedMCPEndpoint(entry.Endpoint)
	entry.BaseURL = mcpBaseURL(entry.ListenAddr, entry.Endpoint)
	entry.GraphRefs = append([]string{}, dedupeStringList(entry.GraphRefs)...)
	entry.Status = strings.TrimSpace(strings.ToLower(entry.Status))
	if entry.Status == "" {
		entry.Status = "running"
	}
	if entry.StartedAt.IsZero() {
		entry.StartedAt = now
	}
	entry.StartedAt = entry.StartedAt.UTC()
	entry.UpdatedAt = now
	registry.Instances[key] = entry
	return writeMCPRuntimeRegistry(path, registry)
}

// markMCPRuntimeRegistryStopped removes one runtime registry entry when the owning MCP process stops.
func markMCPRuntimeRegistryStopped(path string, key string, pid int) error {
	path = strings.TrimSpace(path)
	key = strings.TrimSpace(key)
	if path == "" || key == "" {
		return nil
	}
	registry, err := loadMCPRuntimeRegistry(path)
	if err != nil {
		return err
	}
	entry, ok := registry.Instances[key]
	if !ok {
		return nil
	}
	if pid > 0 && entry.PID > 0 && entry.PID != pid {
		return nil
	}
	now := time.Now().UTC()
	registry.Version = mcpRuntimeRegistryVersion
	registry.UpdatedAt = now
	delete(registry.Instances, key)
	return writeMCPRuntimeRegistry(path, registry)
}

// writeMCPRuntimeRegistry writes one runtime registry payload to disk.
func writeMCPRuntimeRegistry(path string, registry mcpRuntimeRegistry) error {
	raw, err := json.MarshalIndent(registry, "", "  ")
	if err != nil {
		return fmt.Errorf("marshal mcp runtime registry: %w", err)
	}
	return writeFileAtomic(path, append(raw, '\n'), 0o600)
}

// loadTOMLDocument reads a TOML file into a map-backed document.
func loadTOMLDocument(path string) (map[string]any, error) {
	doc := map[string]any{}
	if !fileExists(path) {
		return doc, nil
	}
	_, err := toml.DecodeFile(path, &doc)
	if err != nil {
		return nil, fmt.Errorf("decode codex config: %w", err)
	}
	return doc, nil
}

// encodeTOMLDocument renders a TOML document with deterministic key ordering.
func encodeTOMLDocument(doc map[string]any) ([]byte, error) {
	buffer := new(bytes.Buffer)
	encoder := toml.NewEncoder(buffer)
	encoder.Indent = "  "
	if err := encoder.Encode(doc); err != nil {
		return nil, fmt.Errorf("encode codex config: %w", err)
	}
	return buffer.Bytes(), nil
}

// ensureNestedStringAnyMap returns (or initializes) a nested string->any map by key.
func ensureNestedStringAnyMap(parent map[string]any, key string) map[string]any {
	if parent == nil {
		return nil
	}
	key = strings.TrimSpace(key)
	if key == "" {
		return nil
	}
	if existing, ok := parent[key]; ok && existing != nil {
		if mapped, ok := existing.(map[string]any); ok {
			return mapped
		}
	}
	mapped := map[string]any{}
	parent[key] = mapped
	return mapped
}

// sortedMapKeys returns sorted keys for deterministic map iteration.
func sortedMapKeys(values map[string]any) []string {
	keys := make([]string, 0, len(values))
	for key := range values {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	return keys
}

// anyToString renders an arbitrary value into a trimmed string.
func anyToString(value any) string {
	if value == nil {
		return ""
	}
	switch typed := value.(type) {
	case string:
		return strings.TrimSpace(typed)
	case fmt.Stringer:
		return strings.TrimSpace(typed.String())
	default:
		return strings.TrimSpace(fmt.Sprintf("%v", typed))
	}
}

// mcpRuntimeRegistryPath resolves the local runtime registry path for this TUI session.
func (s *tuiService) mcpRuntimeRegistryPath() (string, error) {
	if s != nil && s.runner != nil {
		return mcpRuntimeRegistryPathForConfig(s.runner.config)
	}
	return mcpRuntimeRegistryPathForConfig(core.Config{})
}

// codexConfigPath resolves the project-local Codex config path for MCP endpoint syncing.
func (s *tuiService) codexConfigPath() (string, error) {
	projectRoot, err := s.tuiProjectRoot()
	if err != nil {
		return "", err
	}
	return filepath.Join(projectRoot, codexConfigDirName, codexConfigFileName), nil
}

// tuiProjectRoot resolves the current project root used for local runtime/config syncing.
func (s *tuiService) tuiProjectRoot() (string, error) {
	if s != nil && s.runner != nil {
		return projectRootForConfigPath(s.runner.config.Meta.ConfigPath)
	}
	return projectRootForConfigPath("")
}

// mcpRuntimeRegistryPathForConfig resolves the runtime registry path from a resolved config.
func mcpRuntimeRegistryPathForConfig(config core.Config) (string, error) {
	projectRoot, err := projectRootForConfigPath(config.Meta.ConfigPath)
	if err != nil {
		return "", err
	}
	return filepath.Join(projectRoot, configDirName, mcpRuntimeRegistryDirName, mcpRuntimeRegistryFileName), nil
}

// projectRootForConfigPath resolves the project root based on a config path fallback.
func projectRootForConfigPath(configPath string) (string, error) {
	configPath = strings.TrimSpace(configPath)
	if configPath != "" {
		if !filepath.IsAbs(configPath) {
			absPath, err := filepath.Abs(configPath)
			if err != nil {
				return "", fmt.Errorf("resolve config path %q: %w", configPath, err)
			}
			configPath = absPath
		}
		configDir := filepath.Dir(configPath)
		if filepath.Base(configDir) == configDirName {
			return filepath.Dir(configDir), nil
		}
		return configDir, nil
	}
	cwd, err := os.Getwd()
	if err != nil {
		return "", fmt.Errorf("resolve project root: %w", err)
	}
	return cwd, nil
}

// writeFileAtomic writes a file atomically by using a temporary sibling file and rename.
func writeFileAtomic(path string, payload []byte, perm os.FileMode) error {
	path = strings.TrimSpace(path)
	if path == "" {
		return fmt.Errorf("write file: path is empty")
	}
	dir := filepath.Dir(path)
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return fmt.Errorf("ensure dir %q: %w", dir, err)
	}
	tmp, err := os.CreateTemp(dir, ".tmp-*")
	if err != nil {
		return fmt.Errorf("create temp file for %q: %w", path, err)
	}
	tmpPath := tmp.Name()
	cleanup := func() {
		_ = os.Remove(tmpPath)
	}
	defer cleanup()
	if _, err := tmp.Write(payload); err != nil {
		_ = tmp.Close()
		return fmt.Errorf("write temp file for %q: %w", path, err)
	}
	if err := tmp.Chmod(perm); err != nil {
		_ = tmp.Close()
		return fmt.Errorf("chmod temp file for %q: %w", path, err)
	}
	if err := tmp.Close(); err != nil {
		return fmt.Errorf("close temp file for %q: %w", path, err)
	}
	if err := os.Rename(tmpPath, path); err != nil {
		return fmt.Errorf("rename temp file for %q: %w", path, err)
	}
	return nil
}
