// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"errors"
	"fmt"
	"sort"
	"strings"
	"sync"
	"time"

	dgraphstore "github.com/evanmschultz/hylla/internal/adapters/storage/dgraph"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// graphRegistry resolves MCP graph references to configured backends.
type graphRegistry struct {
	logger       ports.Logger            // logger reports registry diagnostics.
	schema       string                  // schema caches the Dgraph schema text.
	defaultGraph string                  // defaultGraph selects the default graph.
	strict       bool                    // strict forces explicit graph_ref selection.
	repoGraph    string                  // repoGraph tracks the repo-local graph name.
	graphs       map[string]*graphTarget // graphs maps graph names to targets.
}

// graphTarget captures runtime configuration for a single graph backend.
type graphTarget struct {
	name          string             // name is the registry key.
	backend       string             // backend selects dgraph or hylla.
	addr          string             // addr holds the Dgraph gRPC address.
	baseURL       string             // baseURL holds the Hylla API URL.
	authEnv       string             // authEnv names the auth env var.
	graphDir      string             // graphDir points to local graph data.
	origin        string             // origin describes how the graph was registered.
	storage       ports.StoragePort  // storage is the Dgraph-backed storage port.
	metadataCache *repoMetadataCache // metadataCache caches artifact metadata.
}

// graphInfo summarizes a graph registry entry for MCP responses.
type graphInfo struct {
	Name      string `json:"name"`                // Name is the graph registry key.
	Backend   string `json:"backend"`             // Backend identifies the backend type.
	Addr      string `json:"addr,omitempty"`      // Addr is the Dgraph address when local.
	BaseURL   string `json:"base_url,omitempty"`  // BaseURL is the Hylla API URL.
	AuthEnv   string `json:"auth_env,omitempty"`  // AuthEnv names the auth env var.
	GraphDir  string `json:"graph_dir,omitempty"` // GraphDir is the local graph directory.
	Origin    string `json:"origin"`              // Origin identifies how the graph was registered.
	IsDefault bool   `json:"is_default"`          // IsDefault reports default selection.
}

// graphListResponse is the payload returned by the graph list tool.
type graphListResponse struct {
	DefaultGraph   string      `json:"default_graph"`    // DefaultGraph is the configured default.
	StrictGraphRef bool        `json:"strict_graph_ref"` // StrictGraphRef enforces explicit selection.
	Graphs         []graphInfo `json:"graphs"`           // Graphs lists configured graphs.
}

// configRefreshResponse is the payload returned by the config refresh tool.
type configRefreshResponse struct {
	ConfigPath        string `json:"config_path,omitempty"` // ConfigPath is the resolved config file path.
	graphListResponse        // graphListResponse embeds the refreshed graph list.
}

// newGraphRegistry builds a graph registry from configuration.
func newGraphRegistry(logger ports.Logger, config core.Config, schema string, defaultStorage ports.StoragePort) (*graphRegistry, error) {
	if logger == nil {
		return nil, fmt.Errorf("logger is nil")
	}
	strict := true
	if config.MCP.StrictGraphRef != nil {
		strict = *config.MCP.StrictGraphRef
	}
	discoverRepo := true
	if config.MCP.DiscoverRepoGraph != nil {
		discoverRepo = *config.MCP.DiscoverRepoGraph
	}
	discoverLocal := false
	if config.MCP.DiscoverLocalGraphs != nil {
		discoverLocal = *config.MCP.DiscoverLocalGraphs
	}
	registry := &graphRegistry{
		logger:       logger,
		schema:       strings.TrimSpace(schema),
		defaultGraph: strings.TrimSpace(config.MCP.DefaultGraph),
		strict:       strict,
		graphs:       map[string]*graphTarget{},
	}
	graphs := config.Graphs
	if graphs == nil {
		graphs = core.GraphRegistry{}
	}
	for name, cfg := range graphs {
		if err := registry.addGraph(name, cfg, config, defaultStorage, graphOriginConfig); err != nil {
			return nil, err
		}
	}
	if discoverRepo {
		if repoGraph, err := discoverRepoGraph(logger); err != nil {
			return nil, err
		} else if repoGraph != nil {
			if err := registry.addManifestGraph(*repoGraph, config, defaultStorage); err != nil {
				return nil, err
			}
		}
	}
	if discoverLocal {
		localGraphs, err := discoverLocalGraphs(logger, config.MCP.LocalGraphPaths)
		if err != nil {
			return nil, err
		}
		for _, graph := range localGraphs {
			if err := registry.addManifestGraph(graph, config, defaultStorage); err != nil {
				return nil, err
			}
		}
	}
	if len(registry.graphs) == 0 {
		if err := registry.addGraph("local", core.GraphConfig{
			Backend: "dgraph",
			Addr:    strings.TrimSpace(config.Dgraph.Addr),
		}, config, defaultStorage, graphOriginConfig); err != nil {
			return nil, err
		}
	}
	if registry.defaultGraph == "" && registry.repoGraph != "" {
		registry.defaultGraph = registry.repoGraph
	}
	if len(registry.graphs) == 0 {
		return nil, fmt.Errorf("no graphs configured")
	}
	return registry, nil
}

// buildTarget resolves a single graph configuration into a runtime target.
func (r *graphRegistry) buildTarget(name string, cfg core.GraphConfig, config core.Config, defaultStorage ports.StoragePort, origin string) (*graphTarget, error) {
	backend := strings.TrimSpace(cfg.Backend)
	if backend == "" {
		if strings.TrimSpace(cfg.BaseURL) != "" {
			backend = "hylla"
		} else {
			backend = "dgraph"
		}
	}
	target := &graphTarget{
		name:          name,
		backend:       backend,
		addr:          strings.TrimSpace(cfg.Addr),
		baseURL:       strings.TrimSpace(cfg.BaseURL),
		authEnv:       strings.TrimSpace(cfg.AuthEnv),
		graphDir:      strings.TrimSpace(cfg.GraphDir),
		origin:        origin,
		metadataCache: newRepoMetadataCache(60 * time.Second),
	}
	if target.graphDir != "" && !dirExists(target.graphDir) {
		r.logger.Warn("graph directory missing", "graph", name, "graph_dir", target.graphDir)
	}
	switch backend {
	case "dgraph":
		if target.addr == "" {
			target.addr = strings.TrimSpace(config.Dgraph.Addr)
		}
		if target.addr == "" {
			return nil, fmt.Errorf("graph %q missing dgraph addr", name)
		}
		if defaultStorage != nil && target.addr == strings.TrimSpace(config.Dgraph.Addr) {
			target.storage = defaultStorage
		} else {
			storage, err := dgraphstore.NewStorage(target.addr, r.schema)
			if err != nil {
				return nil, fmt.Errorf("graph %q storage: %w", name, err)
			}
			target.storage = storage
		}
	case "hylla":
		if target.baseURL == "" {
			return nil, fmt.Errorf("graph %q missing base_url", name)
		}
	default:
		return nil, fmt.Errorf("graph %q has unknown backend %q", name, backend)
	}
	return target, nil
}

// addGraph registers a graph configuration in the registry.
func (r *graphRegistry) addGraph(name string, cfg core.GraphConfig, config core.Config, defaultStorage ports.StoragePort, origin string) error {
	if r == nil {
		return fmt.Errorf("graph registry is nil")
	}
	name = strings.TrimSpace(name)
	if name == "" {
		return nil
	}
	resolved := r.uniqueName(name)
	if resolved != name {
		r.logger.Warn("graph name collision resolved", "original", name, "resolved", resolved)
	}
	target, err := r.buildTarget(resolved, cfg, config, defaultStorage, origin)
	if err != nil {
		return err
	}
	r.graphs[resolved] = target
	return nil
}

// addManifestGraph registers a discovered manifest graph in the registry.
func (r *graphRegistry) addManifestGraph(graph manifestGraph, config core.Config, defaultStorage ports.StoragePort) error {
	if r == nil {
		return fmt.Errorf("graph registry is nil")
	}
	if strings.TrimSpace(graph.config.GraphDir) == "" && strings.TrimSpace(graph.graphDir) != "" {
		graph.config.GraphDir = graph.graphDir
	}
	if err := r.addGraph(graph.name, graph.config, config, defaultStorage, graph.origin); err != nil {
		return err
	}
	if graph.origin == graphOriginRepoDiscovery {
		r.repoGraph = r.findByOrigin(graphOriginRepoDiscovery)
	}
	return nil
}

// uniqueName ensures graph names are unique by appending a suffix when needed.
func (r *graphRegistry) uniqueName(name string) string {
	if r == nil {
		return name
	}
	name = strings.TrimSpace(name)
	if name == "" {
		return name
	}
	if _, exists := r.graphs[name]; !exists {
		return name
	}
	for i := 2; i < 1000; i++ {
		candidate := fmt.Sprintf("%s-%d", name, i)
		if _, exists := r.graphs[candidate]; !exists {
			return candidate
		}
	}
	return fmt.Sprintf("%s-%d", name, time.Now().UnixNano())
}

// findByOrigin returns the first graph name matching the origin.
func (r *graphRegistry) findByOrigin(origin string) string {
	if r == nil {
		return ""
	}
	for name, target := range r.graphs {
		if target != nil && target.origin == origin {
			return name
		}
	}
	return ""
}

// selectGraph resolves a graph reference or defaults.
func (r *graphRegistry) selectGraph(graphRef string) (*graphTarget, error) {
	if r == nil {
		return nil, fmt.Errorf("graph registry is nil")
	}
	graphRef = strings.TrimSpace(graphRef)
	if graphRef != "" {
		target, ok := r.graphs[graphRef]
		if !ok {
			return nil, fmt.Errorf("unknown graph_ref %q (available: %s)", graphRef, strings.Join(r.names(), ", "))
		}
		return target, nil
	}
	if r.repoGraph != "" {
		if target, ok := r.graphs[r.repoGraph]; ok {
			return target, nil
		}
	}
	if len(r.graphs) == 1 {
		for _, target := range r.graphs {
			return target, nil
		}
	}
	if r.strict {
		return nil, fmt.Errorf("graph_ref is required (available: %s)", strings.Join(r.names(), ", "))
	}
	if r.defaultGraph != "" {
		if target, ok := r.graphs[r.defaultGraph]; ok {
			return target, nil
		}
	}
	names := r.names()
	if len(names) > 0 {
		return r.graphs[names[0]], nil
	}
	return nil, fmt.Errorf("no graphs configured")
}

// list returns a snapshot of the configured graphs.
func (r *graphRegistry) list() graphListResponse {
	response := graphListResponse{
		DefaultGraph:   r.defaultGraph,
		StrictGraphRef: r.strict,
		Graphs:         make([]graphInfo, 0, len(r.graphs)),
	}
	names := r.names()
	for _, name := range names {
		target := r.graphs[name]
		info := graphInfo{
			Name:      name,
			Backend:   target.backend,
			Addr:      target.addr,
			BaseURL:   target.baseURL,
			AuthEnv:   target.authEnv,
			GraphDir:  target.graphDir,
			Origin:    target.origin,
			IsDefault: name == r.defaultGraph,
		}
		response.Graphs = append(response.Graphs, info)
	}
	return response
}

// names returns sorted graph names.
func (r *graphRegistry) names() []string {
	names := make([]string, 0, len(r.graphs))
	for name := range r.graphs {
		names = append(names, name)
	}
	sort.Strings(names)
	return names
}

// close releases closeable graph resources.
func (r *graphRegistry) close() error {
	if r == nil {
		return nil
	}
	seen := make(map[ports.StoragePort]struct{}, len(r.graphs))
	var errs []error
	for _, target := range r.graphs {
		if target == nil || target.storage == nil {
			continue
		}
		if _, ok := seen[target.storage]; ok {
			continue
		}
		seen[target.storage] = struct{}{}
		closer, ok := target.storage.(interface{ Close() error })
		if !ok {
			continue
		}
		if err := closer.Close(); err != nil {
			errs = append(errs, fmt.Errorf("close graph %q storage: %w", target.name, err))
		}
	}
	return errors.Join(errs...)
}

// requireDgraphStorage returns the Dgraph storage or an error for unsupported backends.
func (g *graphTarget) requireDgraphStorage() (ports.StoragePort, error) {
	if g == nil {
		return nil, fmt.Errorf("graph target is nil")
	}
	if g.backend != "dgraph" {
		return nil, fmt.Errorf("graph %q backend %q is not supported in OSS", g.name, g.backend)
	}
	if g.storage == nil {
		return nil, fmt.Errorf("graph %q storage is not configured", g.name)
	}
	return g.storage, nil
}

// loadRepoMetadata returns cached artifact metadata or loads it from storage.
func (g *graphTarget) loadRepoMetadata(ctx context.Context, repoRef core.ArtifactRef) (core.ArtifactMetadata, bool, error) {
	if g == nil {
		return core.ArtifactMetadata{}, false, fmt.Errorf("graph target is nil")
	}
	if repoRef.ArtifactID == "" {
		return core.ArtifactMetadata{}, false, fmt.Errorf("artifact_ref artifact_id is empty")
	}
	if g.metadataCache != nil {
		if meta, exists, ok := g.metadataCache.Get(repoRef); ok {
			return meta, exists, nil
		}
	}
	storage, err := g.requireDgraphStorage()
	if err != nil {
		return core.ArtifactMetadata{}, false, err
	}
	metadata, exists, err := storage.LoadArtifactMetadata(ctx, repoRef)
	if err != nil {
		return core.ArtifactMetadata{}, false, err
	}
	if g.metadataCache != nil {
		g.metadataCache.Set(repoRef, metadata, exists)
	}
	return metadata, exists, nil
}

// setRepoMetadata updates the cache with fresh artifact metadata.
func (g *graphTarget) setRepoMetadata(repoRef core.ArtifactRef, metadata core.ArtifactMetadata, exists bool) {
	if g == nil || g.metadataCache == nil {
		return
	}
	g.metadataCache.Set(repoRef, metadata, exists)
}

// repoMetadataCache caches artifact metadata lookups with a TTL.
type repoMetadataCache struct {
	ttl   time.Duration                     // ttl bounds cache validity.
	mu    sync.Mutex                        // mu guards the cache map.
	items map[string]repoMetadataCacheEntry // items maps artifact_ref to cache entries.
}

// repoMetadataCacheEntry stores a cached metadata entry.
type repoMetadataCacheEntry struct {
	metadata core.ArtifactMetadata // metadata caches the artifact metadata.
	exists   bool                  // exists reports whether metadata exists.
	expires  time.Time             // expires records the expiry time.
}

// newRepoMetadataCache initializes a metadata cache with a TTL.
func newRepoMetadataCache(ttl time.Duration) *repoMetadataCache {
	return &repoMetadataCache{
		ttl:   ttl,
		items: map[string]repoMetadataCacheEntry{},
	}
}

// Get returns cached metadata when present and valid.
func (c *repoMetadataCache) Get(ref core.ArtifactRef) (core.ArtifactMetadata, bool, bool) {
	if c == nil {
		return core.ArtifactMetadata{}, false, false
	}
	key := ref.String()
	c.mu.Lock()
	defer c.mu.Unlock()
	entry, ok := c.items[key]
	if !ok {
		return core.ArtifactMetadata{}, false, false
	}
	if time.Now().After(entry.expires) {
		delete(c.items, key)
		return core.ArtifactMetadata{}, false, false
	}
	return entry.metadata, entry.exists, true
}

// Set caches metadata for the provided repo reference.
func (c *repoMetadataCache) Set(ref core.ArtifactRef, metadata core.ArtifactMetadata, exists bool) {
	if c == nil {
		return
	}
	key := ref.String()
	if key == "" {
		return
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	c.items[key] = repoMetadataCacheEntry{
		metadata: metadata,
		exists:   exists,
		expires:  time.Now().Add(c.ttl),
	}
}
