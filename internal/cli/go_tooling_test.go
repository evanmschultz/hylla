// Package cli provides shared Go-tooling helper tests for ingest flows.
package cli

import (
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// TestResolveGoToolCacheRoot_RelativeOverride verifies relative cache overrides resolve under the repo root.
func TestResolveGoToolCacheRoot_RelativeOverride(t *testing.T) {
	t.Parallel()

	repoRoot := t.TempDir()
	cacheRoot, err := resolveGoToolCacheRoot(repoRoot, ".hylla/custom-cache")
	if err != nil {
		t.Fatalf("resolveGoToolCacheRoot: %v", err)
	}
	want := filepath.Join(repoRoot, ".hylla", "custom-cache")
	if cacheRoot != want {
		t.Fatalf("cache root = %q, want %q", cacheRoot, want)
	}
}

// TestBuildGoToolEnv_DisableWorkspace verifies shared Go-tool env wiring uses one cache root and disables workspace mode when requested.
func TestBuildGoToolEnv_DisableWorkspace(t *testing.T) {
	t.Parallel()

	repoRoot := t.TempDir()
	env, cacheRoot, err := buildGoToolEnv(repoRoot, ".hylla/cache-root", true)
	if err != nil {
		t.Fatalf("buildGoToolEnv: %v", err)
	}
	if cacheRoot != filepath.Join(repoRoot, ".hylla", "cache-root") {
		t.Fatalf("cache root = %q", cacheRoot)
	}
	for key, want := range map[string]string{
		"GOCACHE":        filepath.Join(cacheRoot, goToolBuildCacheDirName),
		"GOMODCACHE":     filepath.Join(cacheRoot, goToolModCacheDirName),
		"GOPLSCACHE":     cacheRoot,
		"XDG_CACHE_HOME": filepath.Join(cacheRoot, goToolXDGCacheDirName),
		"GOWORK":         "off",
	} {
		if got := envValue(env, key); got != want {
			t.Fatalf("%s = %q, want %q", key, got, want)
		}
	}
}

// TestPrefetchGoModuleDependencies_NoGoMod_NoOp verifies non-module directories do not invoke the runner.
func TestPrefetchGoModuleDependencies_NoGoMod_NoOp(t *testing.T) {
	t.Parallel()

	repoRoot := t.TempDir()
	called := false
	err := prefetchGoModuleDependenciesWithRunner(context.Background(), repoRoot, ".hylla/cache-root", false, nil, func(_ context.Context, _ string, _ []string, _ ...string) error {
		called = true
		return nil
	})
	if err != nil {
		t.Fatalf("prefetchGoModuleDependenciesWithRunner: %v", err)
	}
	if called {
		t.Fatalf("expected runner not to be called without go.mod")
	}
}

// TestPrefetchGoModuleDependencies_InvokesGoModDownloadAll verifies dependency prefetch uses the non-mutating download-all command with shared cache env.
func TestPrefetchGoModuleDependencies_InvokesGoModDownloadAll(t *testing.T) {
	t.Parallel()

	repoRoot := t.TempDir()
	if err := os.WriteFile(filepath.Join(repoRoot, "go.mod"), []byte("module example.com/test\n\ngo 1.26.0\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	var (
		gotRepoRoot string
		gotEnv      []string
		gotArgs     []string
	)
	err := prefetchGoModuleDependenciesWithRunner(context.Background(), repoRoot, ".hylla/cache-root", true, nil, func(_ context.Context, root string, env []string, args ...string) error {
		gotRepoRoot = root
		gotEnv = append([]string(nil), env...)
		gotArgs = append([]string(nil), args...)
		return nil
	})
	if err != nil {
		t.Fatalf("prefetchGoModuleDependenciesWithRunner: %v", err)
	}
	if gotRepoRoot != repoRoot {
		t.Fatalf("repo root = %q, want %q", gotRepoRoot, repoRoot)
	}
	if strings.Join(gotArgs, " ") != "mod download all" {
		t.Fatalf("args = %q, want %q", strings.Join(gotArgs, " "), "mod download all")
	}
	cacheRoot := filepath.Join(repoRoot, ".hylla", "cache-root")
	if got := envValue(gotEnv, "GOMODCACHE"); got != filepath.Join(cacheRoot, goToolModCacheDirName) {
		t.Fatalf("GOMODCACHE = %q", got)
	}
	if got := envValue(gotEnv, "GOWORK"); got != "off" {
		t.Fatalf("GOWORK = %q, want off", got)
	}
}

// envValue returns one environment value from a KEY=value slice.
func envValue(env []string, key string) string {
	prefix := key + "="
	for _, entry := range env {
		if strings.HasPrefix(entry, prefix) {
			return strings.TrimPrefix(entry, prefix)
		}
	}
	return ""
}
