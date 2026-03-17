// Package cli provides tests for MCP graph registry behavior.
package cli

import (
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestGraphRegistry_DefaultsToLocal verifies the implicit local graph is created.
func TestGraphRegistry_DefaultsToLocal(t *testing.T) {
	t.Parallel()
	config := defaultTestConfig()
	disable := false
	config.MCP.DiscoverRepoGraph = &disable
	config.MCP.DiscoverLocalGraphs = &disable
	registry, err := newGraphRegistry(&stubLogger{}, config, "schema", nil)
	if err != nil {
		t.Fatalf("newGraphRegistry: %v", err)
	}
	list := registry.list()
	if len(list.Graphs) != 1 || list.Graphs[0].Name != "local" {
		t.Fatalf("expected local graph entry")
	}
	graph, err := registry.selectGraph("")
	if err != nil {
		t.Fatalf("selectGraph default: %v", err)
	}
	if graph.name != "local" {
		t.Fatalf("expected local graph, got %q", graph.name)
	}
}

// TestGraphRegistry_StrictRequiresGraphRef verifies strict mode requires explicit graph_ref.
func TestGraphRegistry_StrictRequiresGraphRef(t *testing.T) {
	t.Parallel()
	config := defaultTestConfig()
	strict := true
	config.MCP.StrictGraphRef = &strict
	disable := false
	config.MCP.DiscoverRepoGraph = &disable
	config.MCP.DiscoverLocalGraphs = &disable
	config.Graphs = map[string]core.GraphConfig{
		"local":  {Backend: "dgraph", Addr: "localhost:9080"},
		"remote": {Backend: "hylla", BaseURL: "https://api.example.com", AuthEnv: "HYLLA_API_KEY"},
	}
	registry, err := newGraphRegistry(&stubLogger{}, config, "schema", nil)
	if err != nil {
		t.Fatalf("newGraphRegistry: %v", err)
	}
	if _, err := registry.selectGraph(""); err == nil {
		t.Fatalf("expected strict graph_ref error")
	}
}

// TestGraphRegistry_DefaultWhenNotStrict verifies default graph selection when not strict.
func TestGraphRegistry_DefaultWhenNotStrict(t *testing.T) {
	t.Parallel()
	config := defaultTestConfig()
	nonStrict := false
	config.MCP.StrictGraphRef = &nonStrict
	config.MCP.DefaultGraph = "remote"
	disable := false
	config.MCP.DiscoverRepoGraph = &disable
	config.MCP.DiscoverLocalGraphs = &disable
	config.Graphs = map[string]core.GraphConfig{
		"local":  {Backend: "dgraph", Addr: "localhost:9080"},
		"remote": {Backend: "hylla", BaseURL: "https://api.example.com", AuthEnv: "HYLLA_API_KEY"},
	}
	registry, err := newGraphRegistry(&stubLogger{}, config, "schema", nil)
	if err != nil {
		t.Fatalf("newGraphRegistry: %v", err)
	}
	graph, err := registry.selectGraph("")
	if err != nil {
		t.Fatalf("selectGraph default: %v", err)
	}
	if graph.name != "remote" {
		t.Fatalf("expected remote graph, got %q", graph.name)
	}
}

// TestGraphRegistry_RepoDiscovery verifies repo-local graph discovery.
func TestGraphRegistry_RepoDiscovery(t *testing.T) {
	t.Parallel()
	repoRoot := t.TempDir()
	graphDir := filepath.Join(repoRoot, ".hylla", "graph")
	if err := os.MkdirAll(graphDir, 0o755); err != nil {
		t.Fatalf("mkdir graph dir: %v", err)
	}
	manifestPath := filepath.Join(graphDir, "graph.toml")
	if err := os.WriteFile(manifestPath, []byte("addr = \"localhost:9080\"\n"), 0o644); err != nil {
		t.Fatalf("write manifest: %v", err)
	}
	cwd, err := os.Getwd()
	if err != nil {
		t.Fatalf("getwd: %v", err)
	}
	defer func() {
		_ = os.Chdir(cwd)
	}()
	if err := os.Chdir(repoRoot); err != nil {
		t.Fatalf("chdir: %v", err)
	}

	config := defaultTestConfig()
	enable := true
	config.MCP.DiscoverRepoGraph = &enable
	config.MCP.DiscoverLocalGraphs = &enable
	registry, err := newGraphRegistry(&stubLogger{}, config, "schema", nil)
	if err != nil {
		t.Fatalf("newGraphRegistry: %v", err)
	}
	list := registry.list()
	if len(list.Graphs) != 1 {
		t.Fatalf("expected 1 discovered graph, got %d", len(list.Graphs))
	}
	if list.Graphs[0].Origin != graphOriginRepoDiscovery {
		t.Fatalf("expected repo discovery origin, got %q", list.Graphs[0].Origin)
	}
	if canonicalPath(t, list.Graphs[0].GraphDir) != canonicalPath(t, graphDir) {
		t.Fatalf("expected graph_dir %q, got %q", graphDir, list.Graphs[0].GraphDir)
	}
	graph, err := registry.selectGraph("")
	if err != nil {
		t.Fatalf("selectGraph default: %v", err)
	}
	if graph.origin != graphOriginRepoDiscovery {
		t.Fatalf("expected repo graph selected, got %q", graph.origin)
	}
}

// TestGraphRegistry_LocalDiscovery verifies local discovery from configured paths.
func TestGraphRegistry_LocalDiscovery(t *testing.T) {
	t.Parallel()
	repoRoot := t.TempDir()
	graphDir := filepath.Join(repoRoot, ".hylla", "graph")
	if err := os.MkdirAll(graphDir, 0o755); err != nil {
		t.Fatalf("mkdir graph dir: %v", err)
	}
	manifestPath := filepath.Join(graphDir, "graph.toml")
	if err := os.WriteFile(manifestPath, []byte("addr = \"localhost:9080\"\n"), 0o644); err != nil {
		t.Fatalf("write manifest: %v", err)
	}

	config := defaultTestConfig()
	disable := false
	config.MCP.DiscoverRepoGraph = &disable
	enable := true
	config.MCP.DiscoverLocalGraphs = &enable
	config.MCP.LocalGraphPaths = []string{repoRoot}
	registry, err := newGraphRegistry(&stubLogger{}, config, "schema", nil)
	if err != nil {
		t.Fatalf("newGraphRegistry: %v", err)
	}
	list := registry.list()
	if len(list.Graphs) != 1 {
		t.Fatalf("expected 1 local graph, got %d", len(list.Graphs))
	}
	if list.Graphs[0].Origin != graphOriginLocalDiscovery {
		t.Fatalf("expected local discovery origin, got %q", list.Graphs[0].Origin)
	}
	if canonicalPath(t, list.Graphs[0].GraphDir) != canonicalPath(t, graphDir) {
		t.Fatalf("expected graph_dir %q, got %q", graphDir, list.Graphs[0].GraphDir)
	}
	if _, err := registry.selectGraph(""); err != nil {
		t.Fatalf("expected local graph selection, got %v", err)
	}
}

// canonicalPath resolves symlinks for stable comparisons on macOS.
func canonicalPath(t *testing.T, path string) string {
	t.Helper()
	resolved, err := filepath.EvalSymlinks(path)
	if err != nil {
		return path
	}
	return resolved
}

// TestGraphTarget_LoadRepoMetadata verifies metadata caching.
func TestGraphTarget_LoadRepoMetadata(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{
		loadRepoMetadata:   core.ArtifactMetadata{ArtifactRef: core.ArtifactRef{ArtifactID: "repo", Branch: "main"}},
		loadRepoMetadataOK: true,
	}
	graph := &graphTarget{
		name:          "local",
		backend:       "dgraph",
		storage:       storage,
		metadataCache: newRepoMetadataCache(time.Minute),
	}
	repoRef := core.ArtifactRef{ArtifactID: "repo", Branch: "main"}
	meta, exists, err := graph.loadRepoMetadata(contextBackground(), repoRef)
	if err != nil {
		t.Fatalf("loadRepoMetadata: %v", err)
	}
	if !exists || meta.ArtifactRef.ArtifactID != "repo" {
		t.Fatalf("expected metadata to exist")
	}
	_, _, err = graph.loadRepoMetadata(contextBackground(), repoRef)
	if err != nil {
		t.Fatalf("loadRepoMetadata cached: %v", err)
	}
	if storage.loadRepoMetadataCalls != 1 {
		t.Fatalf("expected metadata to be cached")
	}
}

// TestGraphTarget_RequireDgraphStorage verifies storage lookup.
func TestGraphTarget_RequireDgraphStorage(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{}
	graph := &graphTarget{
		name:    "local",
		backend: "dgraph",
		storage: storage,
	}
	got, err := graph.requireDgraphStorage()
	if err != nil {
		t.Fatalf("requireDgraphStorage: %v", err)
	}
	if got != storage {
		t.Fatalf("expected storage to be returned")
	}
}

// TestGraphRegistry_UniqueNameCollision verifies name collision handling.
func TestGraphRegistry_UniqueNameCollision(t *testing.T) {
	t.Parallel()
	registry := &graphRegistry{
		logger: &stubLogger{},
		graphs: map[string]*graphTarget{
			"local": {name: "local"},
		},
	}
	name := registry.uniqueName("local")
	if name == "local" {
		t.Fatalf("expected unique name to be generated")
	}
}
