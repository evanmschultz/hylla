// Package cli wires CLI commands to application services.
package cli

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"

	"github.com/BurntSushi/toml"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

const (
	// graphManifestRelPath is the repo-relative path for graph manifests.
	graphManifestRelPath = ".hylla/graph/graph.toml"
	// graphOriginConfig marks graphs that came from config.
	graphOriginConfig = "config"
	// graphOriginRepoDiscovery marks graphs discovered from the current repo.
	graphOriginRepoDiscovery = "repo_discovery"
	// graphOriginLocalDiscovery marks graphs discovered from configured paths.
	graphOriginLocalDiscovery = "local_discovery"
)

// graphManifest captures repo-local graph configuration.
type graphManifest struct {
	Name     string `toml:"name"`      // Name is an optional graph registry key.
	Backend  string `toml:"backend"`   // Backend selects dgraph or hylla.
	Addr     string `toml:"addr"`      // Addr is the Dgraph gRPC address.
	BaseURL  string `toml:"base_url"`  // BaseURL is the Hylla API URL.
	AuthEnv  string `toml:"auth_env"`  // AuthEnv names the auth env var.
	GraphDir string `toml:"graph_dir"` // GraphDir points to the local graph directory.
}

// manifestGraph holds a discovered graph definition.
type manifestGraph struct {
	name       string           // name is the resolved graph registry key.
	config     core.GraphConfig // config holds graph backend settings.
	repoRoot   string           // repoRoot is the repo root directory, if known.
	manifest   string           // manifest is the manifest file path.
	origin     string           // origin identifies how the graph was discovered.
	graphDir   string           // graphDir is the resolved graph directory.
	originName string           // originName is the manifest name before normalization.
}

// discoverRepoGraph inspects the current directory tree for a repo graph manifest.
func discoverRepoGraph(logger ports.Logger) (*manifestGraph, error) {
	start, err := os.Getwd()
	if err != nil {
		return nil, fmt.Errorf("resolve working directory: %w", err)
	}
	manifestPath, repoRoot := findGraphManifestInParents(start)
	if manifestPath == "" {
		return nil, nil
	}
	manifest, err := loadGraphManifest(manifestPath)
	if err != nil {
		if logger != nil {
			logger.Warn("repo graph manifest invalid", "path", manifestPath, "err", err)
		}
		return nil, nil
	}
	graphDir := resolveManifestGraphDir(manifest.GraphDir, manifestPath)
	config := manifest.toGraphConfig(graphDir)
	name := strings.TrimSpace(manifest.Name)
	if name == "" {
		name = fmt.Sprintf("repo:%s", filepath.Base(repoRoot))
	}
	return &manifestGraph{
		name:       name,
		config:     config,
		repoRoot:   repoRoot,
		manifest:   manifestPath,
		origin:     graphOriginRepoDiscovery,
		graphDir:   graphDir,
		originName: manifest.Name,
	}, nil
}

// discoverLocalGraphs inspects configured paths for graph manifests.
func discoverLocalGraphs(logger ports.Logger, paths []string) ([]manifestGraph, error) {
	if len(paths) == 0 {
		return nil, nil
	}
	var results []manifestGraph
	seen := map[string]struct{}{}
	for _, raw := range paths {
		path := strings.TrimSpace(raw)
		if path == "" {
			continue
		}
		manifestPath, repoRoot := resolveGraphManifestPath(path)
		if manifestPath == "" {
			if logger != nil {
				logger.Warn("local graph path missing manifest", "path", path)
			}
			continue
		}
		if _, ok := seen[manifestPath]; ok {
			continue
		}
		seen[manifestPath] = struct{}{}
		manifest, err := loadGraphManifest(manifestPath)
		if err != nil {
			if logger != nil {
				logger.Warn("local graph manifest invalid", "path", manifestPath, "err", err)
			}
			continue
		}
		graphDir := resolveManifestGraphDir(manifest.GraphDir, manifestPath)
		config := manifest.toGraphConfig(graphDir)
		name := strings.TrimSpace(manifest.Name)
		if name == "" {
			if repoRoot == "" {
				repoRoot = filepath.Dir(manifestPath)
			}
			name = fmt.Sprintf("local:%s", filepath.Base(repoRoot))
		}
		results = append(results, manifestGraph{
			name:       name,
			config:     config,
			repoRoot:   repoRoot,
			manifest:   manifestPath,
			origin:     graphOriginLocalDiscovery,
			graphDir:   graphDir,
			originName: manifest.Name,
		})
	}
	return results, nil
}

// findGraphManifestInParents walks up directories to locate a graph manifest.
func findGraphManifestInParents(start string) (string, string) {
	start = strings.TrimSpace(start)
	if start == "" {
		return "", ""
	}
	dir := start
	for {
		candidate := filepath.Join(dir, filepath.FromSlash(graphManifestRelPath))
		if fileExists(candidate) {
			return candidate, dir
		}
		parent := filepath.Dir(dir)
		if parent == dir {
			return "", ""
		}
		dir = parent
	}
}

// resolveGraphManifestPath normalizes a path to a graph manifest file.
func resolveGraphManifestPath(path string) (string, string) {
	path = strings.TrimSpace(path)
	if path == "" {
		return "", ""
	}
	cleaned := filepath.Clean(path)
	info, err := os.Stat(cleaned)
	if err != nil {
		return "", ""
	}
	if info.IsDir() {
		return resolveManifestFromDir(cleaned)
	}
	return resolveManifestFromFile(cleaned)
}

// resolveManifestFromDir checks common manifest locations under a directory.
func resolveManifestFromDir(dir string) (string, string) {
	candidate := filepath.Join(dir, filepath.FromSlash(graphManifestRelPath))
	if fileExists(candidate) {
		return candidate, dir
	}
	if filepath.Base(dir) == "graph" && filepath.Base(filepath.Dir(dir)) == ".hylla" {
		manifest := filepath.Join(dir, "graph.toml")
		if fileExists(manifest) {
			return manifest, filepath.Dir(filepath.Dir(dir))
		}
	}
	if filepath.Base(dir) == ".hylla" {
		manifest := filepath.Join(dir, "graph", "graph.toml")
		if fileExists(manifest) {
			return manifest, filepath.Dir(dir)
		}
	}
	return "", ""
}

// resolveManifestFromFile normalizes a manifest file path and repo root.
func resolveManifestFromFile(path string) (string, string) {
	if !fileExists(path) {
		return "", ""
	}
	segments := strings.Split(filepath.ToSlash(path), filepath.ToSlash(filepath.FromSlash(graphManifestRelPath)))
	if len(segments) >= 2 {
		repoRoot := strings.TrimSuffix(segments[0], "/")
		if repoRoot != "" {
			return path, filepath.Clean(repoRoot)
		}
	}
	return path, filepath.Dir(path)
}

// loadGraphManifest decodes a manifest file from disk.
func loadGraphManifest(path string) (graphManifest, error) {
	path = strings.TrimSpace(path)
	if path == "" {
		return graphManifest{}, fmt.Errorf("manifest path is empty")
	}
	if !fileExists(path) {
		return graphManifest{}, fmt.Errorf("manifest not found: %s", path)
	}
	var manifest graphManifest
	if _, err := toml.DecodeFile(path, &manifest); err != nil {
		return graphManifest{}, fmt.Errorf("decode manifest: %w", err)
	}
	return manifest, nil
}

// toGraphConfig builds a graph config from a manifest.
func (m graphManifest) toGraphConfig(graphDir string) core.GraphConfig {
	return core.GraphConfig{
		Backend:  strings.TrimSpace(m.Backend),
		Addr:     strings.TrimSpace(m.Addr),
		BaseURL:  strings.TrimSpace(m.BaseURL),
		AuthEnv:  strings.TrimSpace(m.AuthEnv),
		GraphDir: strings.TrimSpace(graphDir),
	}
}

// resolveManifestGraphDir resolves graph_dir relative to the manifest location.
func resolveManifestGraphDir(graphDir, manifestPath string) string {
	graphDir = strings.TrimSpace(graphDir)
	if graphDir == "" {
		return filepath.Dir(manifestPath)
	}
	if filepath.IsAbs(graphDir) {
		return filepath.Clean(graphDir)
	}
	return filepath.Clean(filepath.Join(filepath.Dir(manifestPath), graphDir))
}

// dirExists reports whether a directory exists at the provided path.
func dirExists(path string) bool {
	if strings.TrimSpace(path) == "" {
		return false
	}
	info, err := os.Stat(path)
	if err != nil {
		return false
	}
	return info.IsDir()
}
