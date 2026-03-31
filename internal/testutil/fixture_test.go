// Package testutil provides shared helpers for integration tests.
package testutil

import (
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// TestDiscoverFixtureModules_DiscoversNestedModules verifies module discovery returns
// stable fixture metadata for repo-root and nested modules while skipping ignored dirs.
func TestDiscoverFixtureModules_DiscoversNestedModules(t *testing.T) {
	repoDir := t.TempDir()
	writeFixtureGoMod(t, filepath.Join(repoDir, "go.mod"), "example.com/root")
	writeFixtureGoMod(t, filepath.Join(repoDir, "codec", "go.mod"), "example.com/root/codec")
	writeFixtureGoMod(t, filepath.Join(repoDir, "x", "clock", "go.mod"), "example.com/root/x/clock")
	writeFixtureGoMod(t, filepath.Join(repoDir, "vendor", "ignored", "go.mod"), "example.com/ignored/vendor")
	writeFixtureGoMod(t, filepath.Join(repoDir, ".git", "ignored", "go.mod"), "example.com/ignored/git")
	writeFixtureGoMod(t, filepath.Join(repoDir, "node_modules", "ignored", "go.mod"), "example.com/ignored/node")

	modules, err := discoverFixtureModules(repoDir)
	if err != nil {
		t.Fatalf("discoverFixtureModules: %v", err)
	}
	if len(modules) != 3 {
		t.Fatalf("discoverFixtureModules() count = %d, want 3", len(modules))
	}

	assertFixtureModule(t, modules[0], repoDir, ".", "example.com/root")
	assertFixtureModule(t, modules[1], repoDir, "codec", "example.com/root/codec")
	assertFixtureModule(t, modules[2], repoDir, "x/clock", "example.com/root/x/clock")
}

// TestFixtureModulePathFromGoMod_ParsesModule verifies module-path parsing follows the go.mod declaration.
func TestFixtureModulePathFromGoMod_ParsesModule(t *testing.T) {
	goModPath := filepath.Join(t.TempDir(), "go.mod")
	writeFixtureGoMod(t, goModPath, "example.com/root/codec")

	modulePath, err := fixtureModulePathFromGoMod(goModPath)
	if err != nil {
		t.Fatalf("fixtureModulePathFromGoMod: %v", err)
	}
	if modulePath != "example.com/root/codec" {
		t.Fatalf("fixtureModulePathFromGoMod() = %q, want %q", modulePath, "example.com/root/codec")
	}
}

// TestFixtureModulePathFromGoMod_MissingModule_ReturnsError verifies malformed go.mod files fail clearly.
func TestFixtureModulePathFromGoMod_MissingModule_ReturnsError(t *testing.T) {
	goModPath := filepath.Join(t.TempDir(), "go.mod")
	if err := os.WriteFile(goModPath, []byte("go 1.24.0\n"), 0o644); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}

	if _, err := fixtureModulePathFromGoMod(goModPath); err == nil {
		t.Fatal("fixtureModulePathFromGoMod() error = nil, want non-nil")
	}
}

// TestNormalizeFixtureModuleSubdir_CanonicalizesPaths verifies subdir matching remains stable across caller input forms.
func TestNormalizeFixtureModuleSubdir_CanonicalizesPaths(t *testing.T) {
	cases := map[string]string{
		"":          ".",
		".":         ".",
		"./codec":   "codec",
		"codec/":    "codec",
		"/x/clock/": "x/clock",
	}
	for input, want := range cases {
		if got := normalizeFixtureModuleSubdir(input); got != want {
			t.Fatalf("normalizeFixtureModuleSubdir(%q) = %q, want %q", input, got, want)
		}
	}
}

// TestFixtureModuleBySubdir_FindsNestedModule verifies the helper resolves one nested module by repo-relative path.
func TestFixtureModuleBySubdir_FindsNestedModule(t *testing.T) {
	module := FixtureModuleBySubdir(t, "hylla-fixture-go-2", "codec")
	if module.ModulePath != "github.com/evanmschultz/hylla-fixture-go-2/codec" {
		t.Fatalf("FixtureModuleBySubdir().ModulePath = %q, want %q", module.ModulePath, "github.com/evanmschultz/hylla-fixture-go-2/codec")
	}
}

// TestFixtureModuleByPath_FindsNestedModule verifies the helper resolves one nested module by declared module path.
func TestFixtureModuleByPath_FindsNestedModule(t *testing.T) {
	module := FixtureModuleByPath(t, "hylla-fixture-go-2", "github.com/evanmschultz/hylla-fixture-go-2/x/clock")
	if module.RelativePath != "x/clock" {
		t.Fatalf("FixtureModuleByPath().RelativePath = %q, want %q", module.RelativePath, "x/clock")
	}
}

// TestFixtureModulePaths_ReturnsAllRoots verifies the public helper exposes the discovered module root paths in stable order.
func TestFixtureModulePaths_ReturnsAllRoots(t *testing.T) {
	repoPath := FixtureRepoPath(t, "hylla-fixture-go-2")
	modulePaths := FixtureModulePaths(t, "hylla-fixture-go-2")
	want := []string{
		repoPath,
		filepath.Join(repoPath, "codec"),
		filepath.Join(repoPath, "x", "clock"),
	}
	if len(modulePaths) != len(want) {
		t.Fatalf("FixtureModulePaths() len = %d, want %d (%v)", len(modulePaths), len(want), modulePaths)
	}
	for index := range want {
		if modulePaths[index] != want[index] {
			t.Fatalf("FixtureModulePaths()[%d] = %q, want %q", index, modulePaths[index], want[index])
		}
	}
}

// TestFixtureModulePath_ReturnsRootForDot verifies the convenience helper returns the repo root module when asked for dot.
func TestFixtureModulePath_ReturnsRootForDot(t *testing.T) {
	repoPath := FixtureRepoPath(t, "hylla-fixture-go-2")
	if got := FixtureModulePath(t, "hylla-fixture-go-2", "."); got != repoPath {
		t.Fatalf("FixtureModulePath(root) = %q, want %q", got, repoPath)
	}
}

// TestResolveFixtureRepoPath_UsesExplicitFixtureDir verifies fixture lookup honors an explicit fixture-root override.
func TestResolveFixtureRepoPath_UsesExplicitFixtureDir(t *testing.T) {
	root := t.TempDir()
	repoDir := filepath.Join(root, "custom-fixtures", "sample")
	if err := os.MkdirAll(repoDir, 0o755); err != nil {
		t.Fatalf("mkdir fixture repo: %v", err)
	}
	t.Setenv(fixtureDirEnv, filepath.Join(root, "custom-fixtures"))

	got, err := resolveFixtureRepoPath("sample")
	if err != nil {
		t.Fatalf("resolveFixtureRepoPath(): %v", err)
	}
	if got != repoDir {
		t.Fatalf("resolveFixtureRepoPath() = %q, want %q", got, repoDir)
	}
}

// TestRequireFixtureRepoPath_UsesExplicitFixtureDir verifies strict fixture lookup shares the same env-stable resolution path.
func TestRequireFixtureRepoPath_UsesExplicitFixtureDir(t *testing.T) {
	root := t.TempDir()
	repoDir := filepath.Join(root, "custom-fixtures", "sample-strict")
	if err := os.MkdirAll(repoDir, 0o755); err != nil {
		t.Fatalf("mkdir fixture repo: %v", err)
	}
	t.Setenv(fixtureDirEnv, filepath.Join(root, "custom-fixtures"))

	if got := RequireFixtureRepoPath(t, "sample-strict"); got != repoDir {
		t.Fatalf("RequireFixtureRepoPath() = %q, want %q", got, repoDir)
	}
}

// TestResolveFixtureRepoPath_RetriesTransientStatError verifies transient filesystem lookup failures are retried.
func TestResolveFixtureRepoPath_RetriesTransientStatError(t *testing.T) {
	root := t.TempDir()
	repoDir := filepath.Join(root, "custom-fixtures", "sample-retry")
	if err := os.MkdirAll(repoDir, 0o755); err != nil {
		t.Fatalf("mkdir fixture repo: %v", err)
	}
	t.Setenv(fixtureDirEnv, filepath.Join(root, "custom-fixtures"))

	originalStat := fixtureStat
	originalDelay := fixtureLookupRetryDelay
	t.Cleanup(func() {
		fixtureStat = originalStat
		fixtureLookupRetryDelay = originalDelay
	})

	calls := 0
	fixtureLookupRetryDelay = 0
	fixtureStat = func(path string) (os.FileInfo, error) {
		t.Helper()
		calls++
		if calls == 1 {
			return nil, fs.ErrPermission
		}
		return originalStat(path)
	}

	got, err := resolveFixtureRepoPath("sample-retry")
	if err != nil {
		t.Fatalf("resolveFixtureRepoPath(): %v", err)
	}
	if got != repoDir {
		t.Fatalf("resolveFixtureRepoPath() = %q, want %q", got, repoDir)
	}
	if calls != 2 {
		t.Fatalf("fixture stat calls = %d, want 2", calls)
	}
}

// TestResolveFixtureRepoPath_PreservesUnderlyingStatError verifies non-not-found lookup failures keep their original cause.
func TestResolveFixtureRepoPath_PreservesUnderlyingStatError(t *testing.T) {
	root := t.TempDir()
	if err := os.MkdirAll(filepath.Join(root, "custom-fixtures"), 0o755); err != nil {
		t.Fatalf("mkdir fixture root: %v", err)
	}
	t.Setenv(fixtureDirEnv, filepath.Join(root, "custom-fixtures"))

	originalStat := fixtureStat
	originalDelay := fixtureLookupRetryDelay
	t.Cleanup(func() {
		fixtureStat = originalStat
		fixtureLookupRetryDelay = originalDelay
	})

	fixtureLookupRetryDelay = 0
	fixtureStat = func(string) (os.FileInfo, error) {
		return nil, fs.ErrPermission
	}

	_, err := resolveFixtureRepoPath("sample-permission")
	if err == nil {
		t.Fatal("resolveFixtureRepoPath() error = nil, want non-nil")
	}
	if !errors.Is(err, fs.ErrPermission) {
		t.Fatalf("resolveFixtureRepoPath() error = %v, want permission error", err)
	}
	if !strings.Contains(err.Error(), "unavailable") {
		t.Fatalf("resolveFixtureRepoPath() error = %q, want unavailable context", err.Error())
	}
}

// TestDiscoverFixtureModulePaths_Success verifies the path-only discovery helper mirrors the canonical module roots.
func TestDiscoverFixtureModulePaths_Success(t *testing.T) {
	repoPath := FixtureRepoPath(t, "hylla-fixture-go-2")
	modulePaths, err := discoverFixtureModulePaths(repoPath)
	if err != nil {
		t.Fatalf("discoverFixtureModulePaths(): %v", err)
	}
	if len(modulePaths) != 3 {
		t.Fatalf("discoverFixtureModulePaths() len = %d, want 3", len(modulePaths))
	}
}

// TestFixtureRevParse_ResolvesKnownTag verifies fixture git helpers can resolve a stable tag in the primary fixture repo.
func TestFixtureRevParse_ResolvesKnownTag(t *testing.T) {
	repoPath := FixtureRepoPath(t, "hylla-fixture-go")
	commit := FixtureRevParse(t, repoPath, "v0.5.0")
	if len(commit) != 40 {
		t.Fatalf("FixtureRevParse() len = %d, want 40 (%q)", len(commit), commit)
	}
}

// TestDiscoverFixtureModulePaths_MissingRepo_ReturnsError verifies module discovery reports filesystem errors cleanly.
func TestDiscoverFixtureModulePaths_MissingRepo_ReturnsError(t *testing.T) {
	_, err := discoverFixtureModulePaths(filepath.Join(t.TempDir(), "missing"))
	if err == nil {
		t.Fatal("discoverFixtureModulePaths() error = nil, want non-nil")
	}
}

// TestRepoRoot_FromNestedDirectory_ReturnsNearestHyllaRoot verifies repoRoot requires the Hylla repo markers instead of stopping at an arbitrary module root.
func TestRepoRoot_FromNestedDirectory_ReturnsNearestHyllaRoot(t *testing.T) {
	root := t.TempDir()
	writeFixtureGoMod(t, filepath.Join(root, "go.mod"), "example.com/test")
	if err := os.WriteFile(filepath.Join(root, "magefile.go"), []byte("//go:build mage\n\npackage main\n"), 0o644); err != nil {
		t.Fatalf("write magefile: %v", err)
	}
	nested := filepath.Join(root, "nested", "deeper")
	if err := os.MkdirAll(nested, 0o755); err != nil {
		t.Fatalf("mkdir nested: %v", err)
	}
	originalWD, err := os.Getwd()
	if err != nil {
		t.Fatalf("getwd: %v", err)
	}
	if err := os.Chdir(nested); err != nil {
		t.Fatalf("chdir nested: %v", err)
	}
	t.Cleanup(func() {
		if chdirErr := os.Chdir(originalWD); chdirErr != nil {
			t.Fatalf("restore wd: %v", chdirErr)
		}
	})

	got := repoRoot(t)
	resolvedGot, err := filepath.EvalSymlinks(got)
	if err != nil {
		t.Fatalf("EvalSymlinks(got): %v", err)
	}
	resolvedWant, err := filepath.EvalSymlinks(root)
	if err != nil {
		t.Fatalf("EvalSymlinks(want): %v", err)
	}
	if resolvedGot != resolvedWant {
		t.Fatalf("repoRoot() = %q (resolved %q), want %q (resolved %q)", got, resolvedGot, root, resolvedWant)
	}
}

// TestFixtureRepoPath_FromNestedFixtureModuleCWD_FindsMainRepo verifies fixture lookups still resolve from inside one fixture module working directory.
func TestFixtureRepoPath_FromNestedFixtureModuleCWD_FindsMainRepo(t *testing.T) {
	moduleDir := FixtureModulePath(t, "hylla-fixture-go-2", "codec")
	originalWD, err := os.Getwd()
	if err != nil {
		t.Fatalf("getwd: %v", err)
	}
	if err := os.Chdir(moduleDir); err != nil {
		t.Fatalf("chdir module: %v", err)
	}
	t.Cleanup(func() {
		if chdirErr := os.Chdir(originalWD); chdirErr != nil {
			t.Fatalf("restore wd: %v", chdirErr)
		}
	})

	repoPath := FixtureRepoPath(t, "hylla-fixture-go")
	if !strings.HasSuffix(filepath.ToSlash(repoPath), "/.test-fixtures/hylla-fixture-go") {
		t.Fatalf("FixtureRepoPath() = %q, want path ending in /.test-fixtures/hylla-fixture-go", repoPath)
	}
}

// TestFixtureRepoPath_FromExternalCWD_UsesCallerRepoRoot verifies fixture lookups remain stable even when cwd drifts outside the repo tree.
func TestFixtureRepoPath_FromExternalCWD_UsesCallerRepoRoot(t *testing.T) {
	originalWD, err := os.Getwd()
	if err != nil {
		t.Fatalf("getwd: %v", err)
	}
	external := t.TempDir()
	if err := os.Chdir(external); err != nil {
		t.Fatalf("chdir external: %v", err)
	}
	t.Cleanup(func() {
		if chdirErr := os.Chdir(originalWD); chdirErr != nil {
			t.Fatalf("restore wd: %v", chdirErr)
		}
	})

	repoPath := FixtureRepoPath(t, "hylla-fixture-go-2")
	if !strings.HasSuffix(filepath.ToSlash(repoPath), "/.test-fixtures/hylla-fixture-go-2") {
		t.Fatalf("FixtureRepoPath() = %q, want path ending in /.test-fixtures/hylla-fixture-go-2", repoPath)
	}
}

// TestFileExists_ReportsPresence verifies the local existence helper distinguishes existing and missing files.
func TestFileExists_ReportsPresence(t *testing.T) {
	path := filepath.Join(t.TempDir(), "present.txt")
	if err := os.WriteFile(path, []byte("ok"), 0o644); err != nil {
		t.Fatalf("write file: %v", err)
	}
	if !fileExists(path) {
		t.Fatalf("fileExists(%q) = false, want true", path)
	}
	if fileExists(filepath.Join(filepath.Dir(path), "missing.txt")) {
		t.Fatal("fileExists(missing) = true, want false")
	}
}

// TestIsHyllaRepoRoot_RecognizesTrackedMageMarkers verifies repo-root detection accepts the tracked Mage entrypoint markers.
func TestIsHyllaRepoRoot_RecognizesTrackedMageMarkers(t *testing.T) {
	t.Run("root magefile", func(t *testing.T) {
		root := t.TempDir()
		writeFixtureGoMod(t, filepath.Join(root, "go.mod"), "example.com/test")
		if err := os.WriteFile(filepath.Join(root, "magefile.go"), []byte("//go:build mage\n\npackage main\n"), 0o644); err != nil {
			t.Fatalf("write magefile: %v", err)
		}
		if !isHyllaRepoRoot(root) {
			t.Fatalf("isHyllaRepoRoot(%q) = false, want true", root)
		}
	})

	t.Run("legacy magefiles directory", func(t *testing.T) {
		root := t.TempDir()
		writeFixtureGoMod(t, filepath.Join(root, "go.mod"), "example.com/test")
		if err := os.MkdirAll(filepath.Join(root, "magefiles"), 0o755); err != nil {
			t.Fatalf("mkdir magefiles: %v", err)
		}
		if err := os.WriteFile(filepath.Join(root, "magefiles", "magefile.go"), []byte("//go:build mage\n\npackage main\n"), 0o644); err != nil {
			t.Fatalf("write legacy magefile: %v", err)
		}
		if !isHyllaRepoRoot(root) {
			t.Fatalf("isHyllaRepoRoot(%q) = false, want true", root)
		}
	})

	t.Run("missing mage marker", func(t *testing.T) {
		root := t.TempDir()
		writeFixtureGoMod(t, filepath.Join(root, "go.mod"), "example.com/test")
		if isHyllaRepoRoot(root) {
			t.Fatalf("isHyllaRepoRoot(%q) = true, want false", root)
		}
	})
}

// TestRunGit_InvalidRef_ReturnsError verifies git helper failures preserve stderr context.
func TestRunGit_InvalidRef_ReturnsError(t *testing.T) {
	repoPath := FixtureRepoPath(t, "hylla-fixture-go")
	if _, err := runGit(repoPath, "rev-parse", "does-not-exist"); err == nil {
		t.Fatal("runGit() error = nil, want non-nil")
	}
}

// TestRunGit_RevParseSuccess verifies the git helper returns stdout for successful commands.
func TestRunGit_RevParseSuccess(t *testing.T) {
	repoPath := FixtureRepoPath(t, "hylla-fixture-go")
	output, err := runGit(repoPath, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("runGit(HEAD): %v", err)
	}
	if len(strings.TrimSpace(output)) != 40 {
		t.Fatalf("runGit(HEAD) len = %d, want 40 (%q)", len(strings.TrimSpace(output)), output)
	}
}

// writeFixtureGoMod writes one deterministic go.mod file for fixture-helper tests.
func writeFixtureGoMod(t *testing.T, path string, modulePath string) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatalf("mkdir %s: %v", filepath.Dir(path), err)
	}
	content := "module " + modulePath + "\n\ngo 1.24.0\n"
	if err := os.WriteFile(path, []byte(content), 0o644); err != nil {
		t.Fatalf("write %s: %v", path, err)
	}
}

// assertFixtureModule verifies one discovered module record matches the expected repo-relative metadata.
func assertFixtureModule(t *testing.T, module FixtureModule, repoDir string, relativePath string, modulePath string) {
	t.Helper()
	if module.RepoPath != repoDir {
		t.Fatalf("module.RepoPath = %q, want %q", module.RepoPath, repoDir)
	}
	if module.RelativePath != relativePath {
		t.Fatalf("module.RelativePath = %q, want %q", module.RelativePath, relativePath)
	}
	if module.ModulePath != modulePath {
		t.Fatalf("module.ModulePath = %q, want %q", module.ModulePath, modulePath)
	}
	wantRoot := repoDir
	if relativePath != "." {
		wantRoot = filepath.Join(repoDir, filepath.FromSlash(relativePath))
	}
	if module.Root != wantRoot {
		t.Fatalf("module.Root = %q, want %q", module.Root, wantRoot)
	}
}
