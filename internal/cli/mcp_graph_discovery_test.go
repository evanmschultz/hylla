// Package cli provides tests for MCP graph discovery helpers.
package cli

import (
	"os"
	"path/filepath"
	"testing"
)

// TestResolveGraphManifestPath_File verifies manifest paths resolve to repo roots.
func TestResolveGraphManifestPath_File(t *testing.T) {
	repoRoot := t.TempDir()
	graphDir := filepath.Join(repoRoot, ".hylla", "graph")
	if err := os.MkdirAll(graphDir, 0o755); err != nil {
		t.Fatalf("mkdir graph dir: %v", err)
	}
	manifestPath := filepath.Join(graphDir, "graph.toml")
	if err := os.WriteFile(manifestPath, []byte("addr = \"localhost:9080\"\n"), 0o644); err != nil {
		t.Fatalf("write manifest: %v", err)
	}
	resolved, root := resolveGraphManifestPath(manifestPath)
	if resolved != manifestPath {
		t.Fatalf("expected manifest path %q, got %q", manifestPath, resolved)
	}
	if root != repoRoot {
		t.Fatalf("expected repo root %q, got %q", repoRoot, root)
	}
}

// TestDiscoverLocalGraphs_ManifestPath verifies discovery via direct manifest path.
func TestDiscoverLocalGraphs_ManifestPath(t *testing.T) {
	repoRoot := t.TempDir()
	graphDir := filepath.Join(repoRoot, ".hylla", "graph")
	if err := os.MkdirAll(graphDir, 0o755); err != nil {
		t.Fatalf("mkdir graph dir: %v", err)
	}
	manifestPath := filepath.Join(graphDir, "graph.toml")
	if err := os.WriteFile(manifestPath, []byte("addr = \"localhost:9080\"\n"), 0o644); err != nil {
		t.Fatalf("write manifest: %v", err)
	}
	graphs, err := discoverLocalGraphs(&stubLogger{}, []string{manifestPath})
	if err != nil {
		t.Fatalf("discover local graphs: %v", err)
	}
	if len(graphs) != 1 {
		t.Fatalf("expected 1 graph, got %d", len(graphs))
	}
	if graphs[0].manifest != manifestPath {
		t.Fatalf("expected manifest %q, got %q", manifestPath, graphs[0].manifest)
	}
}

// TestResolveGraphManifestPath_HyllaDir verifies .hylla path resolution.
func TestResolveGraphManifestPath_HyllaDir(t *testing.T) {
	repoRoot := t.TempDir()
	graphDir := filepath.Join(repoRoot, ".hylla", "graph")
	if err := os.MkdirAll(graphDir, 0o755); err != nil {
		t.Fatalf("mkdir graph dir: %v", err)
	}
	manifestPath := filepath.Join(graphDir, "graph.toml")
	if err := os.WriteFile(manifestPath, []byte("addr = \"localhost:9080\"\n"), 0o644); err != nil {
		t.Fatalf("write manifest: %v", err)
	}
	resolved, root := resolveGraphManifestPath(filepath.Join(repoRoot, ".hylla"))
	if resolved != manifestPath {
		t.Fatalf("expected manifest %q, got %q", manifestPath, resolved)
	}
	if root != repoRoot {
		t.Fatalf("expected repo root %q, got %q", repoRoot, root)
	}
}

// TestResolveGraphManifestPath_GraphDir verifies .hylla/graph path resolution.
func TestResolveGraphManifestPath_GraphDir(t *testing.T) {
	repoRoot := t.TempDir()
	graphDir := filepath.Join(repoRoot, ".hylla", "graph")
	if err := os.MkdirAll(graphDir, 0o755); err != nil {
		t.Fatalf("mkdir graph dir: %v", err)
	}
	manifestPath := filepath.Join(graphDir, "graph.toml")
	if err := os.WriteFile(manifestPath, []byte("addr = \"localhost:9080\"\n"), 0o644); err != nil {
		t.Fatalf("write manifest: %v", err)
	}
	resolved, root := resolveGraphManifestPath(graphDir)
	if resolved != manifestPath {
		t.Fatalf("expected manifest %q, got %q", manifestPath, resolved)
	}
	if root != repoRoot {
		t.Fatalf("expected repo root %q, got %q", repoRoot, root)
	}
}

// TestResolveManifestGraphDir_Relative verifies relative graph_dir resolution.
func TestResolveManifestGraphDir_Relative(t *testing.T) {
	repoRoot := t.TempDir()
	manifestPath := filepath.Join(repoRoot, ".hylla", "graph", "graph.toml")
	resolved := resolveManifestGraphDir("data", manifestPath)
	expected := filepath.Join(filepath.Dir(manifestPath), "data")
	if resolved != expected {
		t.Fatalf("expected graph_dir %q, got %q", expected, resolved)
	}
}
