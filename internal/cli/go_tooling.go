// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"

	"github.com/evanmschultz/hylla/internal/ports"
)

const (
	// goToolCacheRootName is the default cache root name used for Go tooling helpers.
	goToolCacheRootName = "hylla"
	// goToolBuildCacheDirName is the Go build cache directory under the cache root.
	goToolBuildCacheDirName = "go-build"
	// goToolModCacheDirName is the Go module cache directory under the cache root.
	goToolModCacheDirName = "go-mod"
	// goToolXDGCacheDirName is the XDG cache directory under the cache root.
	goToolXDGCacheDirName = "xdg-cache"
	// goToolHomeCacheDirName is the HOME override directory under the cache root.
	goToolHomeCacheDirName = "home"
)

// goCommandRunner executes one Go command inside a repo root with one prepared environment.
type goCommandRunner func(ctx context.Context, repoRoot string, env []string, args ...string) error

// prefetchGoModuleDependencies warms module dependencies before gopls starts package loading.
func prefetchGoModuleDependencies(ctx context.Context, repoRoot string, cacheDir string, disableWorkspace bool, logger ports.Logger) error {
	return prefetchGoModuleDependenciesWithRunner(ctx, repoRoot, cacheDir, disableWorkspace, logger, runGoCommand)
}

// prefetchGoModuleDependenciesWithRunner warms module dependencies using one injectable command runner.
func prefetchGoModuleDependenciesWithRunner(ctx context.Context, repoRoot string, cacheDir string, disableWorkspace bool, logger ports.Logger, runner goCommandRunner) error {
	repoRoot = strings.TrimSpace(repoRoot)
	if repoRoot == "" {
		return fmt.Errorf("repo root is empty")
	}
	if runner == nil {
		return fmt.Errorf("go command runner is nil")
	}
	if _, err := os.Stat(filepath.Join(repoRoot, "go.mod")); err != nil {
		if os.IsNotExist(err) {
			return nil
		}
		return fmt.Errorf("stat go.mod: %w", err)
	}
	env, cacheRoot, err := buildGoToolEnv(repoRoot, cacheDir, disableWorkspace)
	if err != nil {
		return err
	}
	if logger != nil {
		logger.Debug("go dependency prefetch start", "repo_root", repoRoot, "cache_root", cacheRoot)
	}
	if err := runner(ctx, repoRoot, env, "mod", "download", "all"); err != nil {
		return err
	}
	if logger != nil {
		logger.Debug("go dependency prefetch complete", "repo_root", repoRoot, "cache_root", cacheRoot)
	}
	return nil
}

// buildGoToolEnv builds environment overrides for Go tooling that should share one cache root.
func buildGoToolEnv(repoRoot string, cacheDir string, disableWorkspace bool) ([]string, string, error) {
	cacheRoot, err := resolveGoToolCacheRoot(repoRoot, cacheDir)
	if err != nil {
		return nil, "", err
	}
	buildDir := filepath.Join(cacheRoot, goToolBuildCacheDirName)
	modDir := filepath.Join(cacheRoot, goToolModCacheDirName)
	xdgDir := filepath.Join(cacheRoot, goToolXDGCacheDirName)
	homeDir := filepath.Join(cacheRoot, goToolHomeCacheDirName)
	for _, dir := range []string{buildDir, modDir, xdgDir} {
		if err := os.MkdirAll(dir, 0o700); err != nil {
			return nil, "", fmt.Errorf("mkdir %s: %w", dir, err)
		}
	}
	overrides := map[string]string{
		"GOCACHE":        buildDir,
		"GOMODCACHE":     modDir,
		"GOPLSCACHE":     cacheRoot,
		"XDG_CACHE_HOME": xdgDir,
	}
	if shouldOverrideGoToolHome() {
		if err := os.MkdirAll(homeDir, 0o700); err != nil {
			return nil, "", fmt.Errorf("mkdir %s: %w", homeDir, err)
		}
		overrides["HOME"] = homeDir
		if os.Getenv("GOPATH") == "" {
			if userHome, err := os.UserHomeDir(); err == nil && strings.TrimSpace(userHome) != "" {
				overrides["GOPATH"] = filepath.Join(userHome, "go")
			}
		}
	}
	for key, value := range goToolEnvOverrides(disableWorkspace) {
		overrides[key] = value
	}
	return mergeCommandEnv(os.Environ(), overrides), cacheRoot, nil
}

// resolveGoToolCacheRoot chooses the shared cache root for Go tooling helpers.
func resolveGoToolCacheRoot(repoRoot string, cacheDir string) (string, error) {
	repoRoot = strings.TrimSpace(repoRoot)
	if repoRoot == "" {
		return "", fmt.Errorf("repo root is empty")
	}
	cacheDir = strings.TrimSpace(cacheDir)
	if cacheDir != "" {
		if !filepath.IsAbs(cacheDir) {
			cacheDir = filepath.Join(repoRoot, cacheDir)
		}
		if err := ensureWritableGoToolDir(cacheDir); err != nil {
			return "", fmt.Errorf("cache dir override: %w", err)
		}
		return cacheDir, nil
	}
	var candidates []string
	if userCache, err := os.UserCacheDir(); err == nil && strings.TrimSpace(userCache) != "" {
		candidates = append(candidates, filepath.Join(userCache, goToolCacheRootName))
	}
	candidates = append(candidates, filepath.Join(repoRoot, ".hylla", "cache"))
	candidates = append(candidates, filepath.Join(os.TempDir(), goToolCacheRootName))
	var lastErr error
	for _, candidate := range candidates {
		if err := ensureWritableGoToolDir(candidate); err == nil {
			return candidate, nil
		} else {
			lastErr = err
		}
	}
	if lastErr == nil {
		lastErr = fmt.Errorf("no cache roots available")
	}
	return "", fmt.Errorf("resolve cache root: %w", lastErr)
}

// mergeCommandEnv overlays explicit environment variables onto one base environment slice.
func mergeCommandEnv(base []string, overrides map[string]string) []string {
	if len(overrides) == 0 {
		return base
	}
	merged := make([]string, 0, len(base)+len(overrides))
	seen := make(map[string]struct{}, len(overrides))
	for _, entry := range base {
		parts := strings.SplitN(entry, "=", 2)
		key := strings.TrimSpace(parts[0])
		if value, ok := overrides[key]; ok {
			merged = append(merged, key+"="+value)
			seen[key] = struct{}{}
			continue
		}
		merged = append(merged, entry)
	}
	for key, value := range overrides {
		if _, ok := seen[key]; ok {
			continue
		}
		merged = append(merged, key+"="+value)
	}
	return merged
}

// shouldOverrideGoToolHome reports whether Go tooling should isolate HOME under the cache root.
func shouldOverrideGoToolHome() bool {
	if runtime.GOOS != "darwin" {
		return false
	}
	userCache, err := os.UserCacheDir()
	if err != nil {
		return true
	}
	return !canWriteGoToolDir(userCache)
}

// canWriteGoToolDir reports whether the provided directory can be created and written.
func canWriteGoToolDir(path string) bool {
	return ensureWritableGoToolDir(path) == nil
}

// ensureWritableGoToolDir creates a directory and verifies it is writable.
func ensureWritableGoToolDir(path string) error {
	path = strings.TrimSpace(path)
	if path == "" {
		return fmt.Errorf("path is empty")
	}
	if err := os.MkdirAll(path, 0o700); err != nil {
		return err
	}
	probe, err := os.CreateTemp(path, ".hylla-writecheck-*")
	if err != nil {
		return err
	}
	name := probe.Name()
	if err := probe.Close(); err != nil {
		return err
	}
	if err := os.Remove(name); err != nil {
		return err
	}
	return nil
}

// runGoCommand executes one Go command inside the requested repo root and returns a wrapped error on failure.
func runGoCommand(ctx context.Context, repoRoot string, env []string, args ...string) error {
	command := exec.CommandContext(ctx, "go", args...)
	command.Dir = repoRoot
	command.Env = env
	output, err := command.CombinedOutput()
	if err != nil {
		return fmt.Errorf("go %s: %w (%s)", strings.Join(args, " "), err, strings.TrimSpace(string(output)))
	}
	return nil
}
