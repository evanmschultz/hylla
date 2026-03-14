package gopls

import (
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
)

// TestResolveCacheRoot_OverrideRelative verifies relative overrides resolve under the repo root.
func TestResolveCacheRoot_OverrideRelative(t *testing.T) {
	root := t.TempDir()
	got, err := resolveCacheRoot(root, "cache-dir")
	if err != nil {
		t.Fatalf("resolve cache root: %v", err)
	}
	want := filepath.Join(root, "cache-dir")
	if got != want {
		t.Fatalf("cache root mismatch: got %q want %q", got, want)
	}
	if _, err := os.Stat(got); err != nil {
		t.Fatalf("cache root not created: %v", err)
	}
}

// TestResolveCacheRoot_OverrideUnwritable verifies unwritable overrides are rejected.
func TestResolveCacheRoot_OverrideUnwritable(t *testing.T) {
	if runtime.GOOS == "windows" {
		t.Skip("chmod semantics differ on windows")
	}
	root := t.TempDir()
	bad := filepath.Join(root, "bad-cache")
	if err := os.MkdirAll(bad, 0o500); err != nil {
		t.Fatalf("mkdir bad cache dir: %v", err)
	}
	if _, err := resolveCacheRoot(root, bad); err == nil {
		t.Fatalf("expected error for unwritable override")
	}
}

// TestResolveCacheEnv_OverrideSetsEnv verifies cache env variables are set for overrides.
func TestResolveCacheEnv_OverrideSetsEnv(t *testing.T) {
	root := t.TempDir()
	cache, err := resolveCacheEnv(root, "cache-dir", nil)
	if err != nil {
		t.Fatalf("resolve cache env: %v", err)
	}
	wantRoot := filepath.Join(root, "cache-dir")
	if cache.Root != wantRoot {
		t.Fatalf("cache root mismatch: got %q want %q", cache.Root, wantRoot)
	}
	envMap := envSliceToMap(cache.Env)
	if envMap["GOCACHE"] != filepath.Join(wantRoot, cacheBuildDir) {
		t.Fatalf("GOCACHE mismatch: got %q want %q", envMap["GOCACHE"], filepath.Join(wantRoot, cacheBuildDir))
	}
	if envMap["GOMODCACHE"] != filepath.Join(wantRoot, cacheModDir) {
		t.Fatalf("GOMODCACHE mismatch: got %q want %q", envMap["GOMODCACHE"], filepath.Join(wantRoot, cacheModDir))
	}
	if envMap["GOPLSCACHE"] != wantRoot {
		t.Fatalf("GOPLSCACHE mismatch: got %q want %q", envMap["GOPLSCACHE"], wantRoot)
	}
	if envMap["XDG_CACHE_HOME"] != filepath.Join(wantRoot, cacheXDGDir) {
		t.Fatalf("XDG_CACHE_HOME mismatch: got %q want %q", envMap["XDG_CACHE_HOME"], filepath.Join(wantRoot, cacheXDGDir))
	}
}

// TestResolveCacheEnv_EnvOverrides verifies explicit environment overrides are merged into the cache env.
func TestResolveCacheEnv_EnvOverrides(t *testing.T) {
	root := t.TempDir()
	cache, err := resolveCacheEnv(root, "cache-dir", map[string]string{"GOWORK": "off"})
	if err != nil {
		t.Fatalf("resolve cache env: %v", err)
	}
	envMap := envSliceToMap(cache.Env)
	if envMap["GOWORK"] != "off" {
		t.Fatalf("GOWORK = %q, want off", envMap["GOWORK"])
	}
}

// envSliceToMap converts KEY=VALUE pairs into a map for assertions.
func envSliceToMap(env []string) map[string]string {
	out := make(map[string]string, len(env))
	for _, kv := range env {
		parts := strings.SplitN(kv, "=", 2)
		if len(parts) != 2 {
			continue
		}
		out[parts[0]] = parts[1]
	}
	return out
}
