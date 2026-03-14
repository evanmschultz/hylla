// Package gopls implements the LSP port using the gopls language server.
package gopls

import (
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"strings"
)

// cacheDirName is the default directory name under the user cache root.
const cacheDirName = "hylla"

// cacheBuildDir is the subdirectory used for Go build artifacts.
const cacheBuildDir = "go-build"

// cacheModDir is the subdirectory used for the Go module cache.
const cacheModDir = "go-mod"

// cacheXDGDir is the subdirectory used for XDG cache redirection.
const cacheXDGDir = "xdg-cache"

// cacheHomeDir is the subdirectory used when overriding HOME for gopls.
const cacheHomeDir = "home"

// Logger provides the minimal debug logging surface used by the gopls adapter.
type Logger interface {
	// Debug logs a debug-level message with optional structured key/value pairs.
	Debug(msg string, keyvals ...any)
}

// lspOptions collects optional configuration for the gopls client.
type lspOptions struct {
	// cacheDir overrides the default cache root for gopls and Go tooling.
	cacheDir string
	// logger emits debug-level diagnostics when configured.
	logger Logger
	// debugLogging enables extra gopls diagnostics like logfiles and rpc traces.
	debugLogging bool
	// envOverrides applies additional environment overrides for gopls and go/packages helpers.
	envOverrides map[string]string
}

// Option configures the gopls client.
type Option func(*lspOptions)

// WithCacheDir overrides the default cache root used for gopls and Go tool caches.
func WithCacheDir(cacheDir string) Option {
	return func(opts *lspOptions) {
		if opts == nil {
			return
		}
		opts.cacheDir = cacheDir
	}
}

// WithLogger configures a logger for gopls debug diagnostics.
func WithLogger(logger Logger) Option {
	return func(opts *lspOptions) {
		if opts == nil {
			return
		}
		opts.logger = logger
	}
}

// WithDebugLogging toggles extra gopls diagnostics like logfiles and rpc traces.
func WithDebugLogging(enabled bool) Option {
	return func(opts *lspOptions) {
		if opts == nil {
			return
		}
		opts.debugLogging = enabled
	}
}

// WithEnvOverrides applies additional environment overrides for gopls and helper package loading.
func WithEnvOverrides(overrides map[string]string) Option {
	return func(opts *lspOptions) {
		if opts == nil || len(overrides) == 0 {
			return
		}
		opts.envOverrides = cloneEnvOverrides(overrides)
	}
}

// cacheEnv captures the cache directories and environment overrides for gopls.
type cacheEnv struct {
	// Root is the resolved cache root.
	Root string
	// BuildDir is the Go build cache directory.
	BuildDir string
	// ModDir is the Go module cache directory.
	ModDir string
	// XDGDir is the XDG cache directory for tools that consult it.
	XDGDir string
	// HomeDir is the HOME override used for gopls when needed.
	HomeDir string
	// Env is the final environment slice for the gopls process.
	Env []string
}

// resolveCacheEnv builds cache directories and env overrides for gopls.
func resolveCacheEnv(rootDir, override string, envOverrides map[string]string) (cacheEnv, error) {
	root, err := resolveCacheRoot(rootDir, override)
	if err != nil {
		return cacheEnv{}, err
	}
	buildDir := filepath.Join(root, cacheBuildDir)
	modDir := filepath.Join(root, cacheModDir)
	xdgDir := filepath.Join(root, cacheXDGDir)
	homeDir := filepath.Join(root, cacheHomeDir)

	for _, dir := range []string{buildDir, modDir, xdgDir} {
		if err := ensureWritableDir(dir); err != nil {
			return cacheEnv{}, fmt.Errorf("cache dir %s: %w", dir, err)
		}
	}

	overrides := map[string]string{
		"GOCACHE":        buildDir,
		"GOMODCACHE":     modDir,
		"GOPLSCACHE":     root,
		"XDG_CACHE_HOME": xdgDir,
	}

	if shouldOverrideHome() {
		if err := ensureWritableDir(homeDir); err != nil {
			return cacheEnv{}, fmt.Errorf("cache dir %s: %w", homeDir, err)
		}
		overrides["HOME"] = homeDir
		if os.Getenv("GOPATH") == "" {
			if home, err := os.UserHomeDir(); err == nil {
				overrides["GOPATH"] = filepath.Join(home, "go")
			}
		}
	}
	for key, value := range envOverrides {
		key = strings.TrimSpace(key)
		if key == "" {
			continue
		}
		overrides[key] = value
	}

	env := mergeEnv(os.Environ(), overrides)
	return cacheEnv{
		Root:     root,
		BuildDir: buildDir,
		ModDir:   modDir,
		XDGDir:   xdgDir,
		HomeDir:  homeDir,
		Env:      env,
	}, nil
}

// cloneEnvOverrides copies environment overrides for stable option handling.
func cloneEnvOverrides(overrides map[string]string) map[string]string {
	if len(overrides) == 0 {
		return nil
	}
	cloned := make(map[string]string, len(overrides))
	for key, value := range overrides {
		key = strings.TrimSpace(key)
		if key == "" {
			continue
		}
		cloned[key] = value
	}
	if len(cloned) == 0 {
		return nil
	}
	return cloned
}

// resolveCacheRoot chooses a writable cache root for gopls and Go tooling.
func resolveCacheRoot(rootDir, override string) (string, error) {
	rootDir = strings.TrimSpace(rootDir)
	if rootDir == "" {
		return "", fmt.Errorf("root dir is empty")
	}
	override = strings.TrimSpace(override)
	if override != "" {
		resolved := override
		if !filepath.IsAbs(resolved) {
			resolved = filepath.Join(rootDir, resolved)
		}
		if err := ensureWritableDir(resolved); err != nil {
			return "", fmt.Errorf("cache dir override: %w", err)
		}
		return resolved, nil
	}

	var candidates []string
	if userCache, err := os.UserCacheDir(); err == nil && strings.TrimSpace(userCache) != "" {
		candidates = append(candidates, filepath.Join(userCache, cacheDirName))
	}
	candidates = append(candidates, filepath.Join(rootDir, ".hylla", "cache"))
	candidates = append(candidates, filepath.Join(os.TempDir(), cacheDirName))

	var lastErr error
	for _, candidate := range candidates {
		if err := ensureWritableDir(candidate); err == nil {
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

// ensureWritableDir creates the directory (if needed) and verifies write access.
func ensureWritableDir(path string) error {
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

// shouldOverrideHome reports whether HOME should be redirected for gopls.
func shouldOverrideHome() bool {
	if runtime.GOOS != "darwin" {
		return false
	}
	userCache, err := os.UserCacheDir()
	if err != nil {
		return true
	}
	return !canWriteDir(userCache)
}

// canWriteDir returns true if the directory is writable (creating it if needed).
func canWriteDir(path string) bool {
	return ensureWritableDir(path) == nil
}

// mergeEnv overlays overrides on top of base and returns the merged slice.
func mergeEnv(base []string, overrides map[string]string) []string {
	if len(overrides) == 0 {
		return base
	}
	out := make([]string, 0, len(base)+len(overrides))
	used := make(map[string]struct{}, len(overrides))
	for _, kv := range base {
		key := kv
		if idx := strings.Index(kv, "="); idx >= 0 {
			key = kv[:idx]
		}
		if value, ok := overrides[key]; ok {
			out = append(out, key+"="+value)
			used[key] = struct{}{}
			continue
		}
		out = append(out, kv)
	}
	for key, value := range overrides {
		if _, ok := used[key]; ok {
			continue
		}
		out = append(out, key+"="+value)
	}
	return out
}
