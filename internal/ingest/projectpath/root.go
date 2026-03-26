// Package projectpath resolves repo-root-scoped filesystem paths for local Hylla runtime data.
package projectpath

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"
)

const (
	// hyllaConfigDirName is the conventional project-local Hylla config/runtime directory.
	hyllaConfigDirName = ".hylla"
)

// ResolveProjectRoot resolves the project root for repo-local runtime files.
func ResolveProjectRoot(configPath string) (string, error) {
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
		if filepath.Base(configDir) == hyllaConfigDirName {
			return filepath.Dir(configDir), nil
		}
		return configDir, nil
	}

	cwd, err := os.Getwd()
	if err != nil {
		return "", fmt.Errorf("resolve project root: %w", err)
	}
	root, err := FindRepoRoot(cwd)
	if err == nil {
		return root, nil
	}
	return cwd, nil
}

// FindRepoRoot walks upward to locate the repo root for repo-local Hylla paths.
func FindRepoRoot(start string) (string, error) {
	start = strings.TrimSpace(start)
	if start == "" {
		return "", fmt.Errorf("repo root is empty")
	}
	abs, err := filepath.Abs(start)
	if err != nil {
		return "", fmt.Errorf("abs repo dir: %w", err)
	}
	info, err := os.Stat(abs)
	if err != nil {
		return "", fmt.Errorf("stat repo dir: %w", err)
	}
	dir := abs
	if !info.IsDir() {
		dir = filepath.Dir(abs)
	}

	moduleRoot := ""
	for {
		if repoMarkerExists(filepath.Join(dir, ".git")) || repoMarkerExists(filepath.Join(dir, "go.work")) {
			return dir, nil
		}
		if repoMarkerExists(filepath.Join(dir, "go.mod")) {
			moduleRoot = dir
		}
		parent := filepath.Dir(dir)
		if parent == dir {
			if moduleRoot != "" {
				return moduleRoot, nil
			}
			return "", fmt.Errorf("repo root not found for %s", start)
		}
		dir = parent
	}
}

// repoMarkerExists reports whether one repo-root marker exists on disk.
func repoMarkerExists(path string) bool {
	if strings.TrimSpace(path) == "" {
		return false
	}
	_, err := os.Stat(path)
	return err == nil
}
