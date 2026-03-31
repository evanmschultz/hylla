// Package testutil provides shared helpers for integration tests.
package testutil

import (
	"bytes"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"sort"
	"strings"
	"testing"
	"time"
)

const (
	// fixtureDirEnv names the optional fixture-root override used by gated test recipes.
	fixtureDirEnv = "HYLLA_FIXTURE_DIR"
	// fixtureLookupAttempts retries transient fixture stat failures before surfacing an error.
	fixtureLookupAttempts = 3
)

var (
	// fixtureLookupRetryDelay spaces retries for transient fixture lookup failures.
	fixtureLookupRetryDelay = 25 * time.Millisecond
	// fixtureStat reads one fixture path from the filesystem and is overrideable in tests.
	fixtureStat = os.Stat
)

// FixtureModule describes one discovered Go module root inside a fixture repo.
type FixtureModule struct {
	RepoPath     string
	Root         string
	ModulePath   string
	RelativePath string
}

// FixtureRepoPath returns the absolute path to a cloned fixture repo or skips the test.
func FixtureRepoPath(t *testing.T, name string) string {
	t.Helper()

	path, err := resolveFixtureRepoPath(name)
	if err != nil {
		t.Skipf("%v", err)
	}
	return path
}

// RequireFixtureRepoPath returns the absolute path to a cloned fixture repo or fails the test.
func RequireFixtureRepoPath(t *testing.T, name string) string {
	t.Helper()

	path, err := resolveFixtureRepoPath(name)
	if err != nil {
		t.Fatalf("%v", err)
	}
	return path
}

// resolveFixtureRepoPath resolves one fixture repo path independent of process working-directory drift.
func resolveFixtureRepoPath(name string) (string, error) {
	name = strings.TrimSpace(name)
	if name == "" {
		return "", fmt.Errorf("fixture repo name is required")
	}
	baseDir := fixtureBaseDir()
	path := filepath.Join(baseDir, name)
	var lastErr error
	for attempt := 1; attempt <= fixtureLookupAttempts; attempt++ {
		info, err := fixtureStat(path)
		if err == nil {
			if info.IsDir() {
				return path, nil
			}
			return "", fmt.Errorf("fixture repo %q at %q is not a directory", name, path)
		}
		lastErr = err
		if errors.Is(err, os.ErrNotExist) || attempt == fixtureLookupAttempts {
			break
		}
		time.Sleep(fixtureLookupRetryDelay)
	}
	if errors.Is(lastErr, os.ErrNotExist) {
		return "", fmt.Errorf("fixture repo %q not found at %q; run mage check or mage checkPkg to populate .test-fixtures", name, path)
	}
	return "", fmt.Errorf("fixture repo %q unavailable at %q: %w", name, path, lastErr)
}

// fixtureBaseDir resolves the fixture root from an explicit override or the Hylla repo root.
func fixtureBaseDir() string {
	if override := strings.TrimSpace(os.Getenv(fixtureDirEnv)); override != "" {
		if absOverride, err := filepath.Abs(override); err == nil {
			return filepath.Clean(absOverride)
		}
		return filepath.Clean(override)
	}
	return filepath.Join(repoRootFromCaller(), ".test-fixtures")
}

// FixtureModuleBySubdir returns one discovered fixture module by repo-relative subdir.
func FixtureModuleBySubdir(t *testing.T, name string, relativePath string) FixtureModule {
	t.Helper()

	target := normalizeFixtureModuleSubdir(relativePath)
	for _, module := range FixtureModules(t, name) {
		if module.RelativePath == target {
			return module
		}
	}
	t.Fatalf("fixture module %q not found in %q", target, name)
	return FixtureModule{}
}

// FixtureModuleByPath returns one discovered fixture module by declared module path.
func FixtureModuleByPath(t *testing.T, name string, modulePath string) FixtureModule {
	t.Helper()

	modulePath = strings.TrimSpace(modulePath)
	for _, module := range FixtureModules(t, name) {
		if module.ModulePath == modulePath {
			return module
		}
	}
	t.Fatalf("fixture module path %q not found in %q", modulePath, name)
	return FixtureModule{}
}

// FixtureModules returns all discovered fixture modules with stable metadata.
func FixtureModules(t *testing.T, name string) []FixtureModule {
	t.Helper()

	return FixtureModulesForRepo(t, FixtureRepoPath(t, name))
}

// FixtureModulesForRepo returns all discovered fixture modules for one explicit repo path.
func FixtureModulesForRepo(t *testing.T, repoPath string) []FixtureModule {
	t.Helper()

	modules, err := discoverFixtureModules(repoPath)
	if err != nil {
		t.Fatalf("discover fixture modules for %q: %v", repoPath, err)
	}
	if len(modules) == 0 {
		t.Fatalf("fixture repo %q has no discovered modules", repoPath)
	}
	return modules
}

// FixtureModulePath returns the absolute path to one module root inside a cloned fixture repo.
func FixtureModulePath(t *testing.T, name string, relativePath string) string {
	t.Helper()

	return FixtureModuleBySubdir(t, name, relativePath).Root
}

// FixtureModulePaths returns all discovered module roots inside a cloned fixture repo.
func FixtureModulePaths(t *testing.T, name string) []string {
	t.Helper()

	modules := FixtureModules(t, name)
	modulePaths := make([]string, 0, len(modules))
	for _, module := range modules {
		modulePaths = append(modulePaths, module.Root)
	}
	return modulePaths
}

// FixtureRevParse resolves a git ref to a commit hash for the fixture repo.
func FixtureRevParse(t *testing.T, repoPath, ref string) string {
	t.Helper()

	output, err := runGit(repoPath, "rev-parse", ref)
	if err != nil {
		t.Fatalf("git rev-parse %s: %v", ref, err)
	}
	return strings.TrimSpace(output)
}

// discoverFixtureModulePaths walks one fixture repo and returns every module root in sorted order.
func discoverFixtureModulePaths(repoPath string) ([]string, error) {
	modules, err := discoverFixtureModules(repoPath)
	if err != nil {
		return nil, err
	}
	modulePaths := make([]string, 0, len(modules))
	for _, module := range modules {
		modulePaths = append(modulePaths, module.Root)
	}
	return modulePaths, nil
}

// discoverFixtureModules walks one fixture repo and returns every module in stable order.
func discoverFixtureModules(repoPath string) ([]FixtureModule, error) {
	repoPath = filepath.Clean(strings.TrimSpace(repoPath))
	if repoPath == "" {
		return nil, fmt.Errorf("repo path is required")
	}
	modules := make([]FixtureModule, 0, 4)
	if err := filepath.WalkDir(repoPath, func(path string, entry fs.DirEntry, walkErr error) error {
		if walkErr != nil {
			return walkErr
		}
		if entry.IsDir() {
			switch entry.Name() {
			case ".git", "vendor", "node_modules":
				if path != repoPath {
					return filepath.SkipDir
				}
			}
			return nil
		}
		if entry.Name() != "go.mod" {
			return nil
		}
		moduleRoot := filepath.Dir(path)
		modulePath, err := fixtureModulePathFromGoMod(path)
		if err != nil {
			return err
		}
		relativePath, err := filepath.Rel(repoPath, moduleRoot)
		if err != nil {
			return fmt.Errorf("fixture module relative path for %s: %w", moduleRoot, err)
		}
		modules = append(modules, FixtureModule{
			RepoPath:     repoPath,
			Root:         moduleRoot,
			ModulePath:   modulePath,
			RelativePath: normalizeFixtureModuleSubdir(relativePath),
		})
		return nil
	}); err != nil {
		return nil, err
	}
	sort.Slice(modules, func(i int, j int) bool {
		if modules[i].RelativePath == modules[j].RelativePath {
			return modules[i].ModulePath < modules[j].ModulePath
		}
		return modules[i].RelativePath < modules[j].RelativePath
	})
	return modules, nil
}

// fixtureModulePathFromGoMod extracts the declared module path from one fixture go.mod file.
func fixtureModulePathFromGoMod(goModPath string) (string, error) {
	content, err := os.ReadFile(goModPath)
	if err != nil {
		return "", fmt.Errorf("read %s: %w", goModPath, err)
	}
	for _, rawLine := range strings.Split(string(content), "\n") {
		line := strings.TrimSpace(rawLine)
		if strings.HasPrefix(line, "module ") {
			fields := strings.Fields(line)
			if len(fields) >= 2 {
				return strings.TrimSpace(fields[1]), nil
			}
		}
	}
	return "", fmt.Errorf("module path not found in %s", goModPath)
}

// normalizeFixtureModuleSubdir canonicalizes one fixture module subdir for stable matching.
func normalizeFixtureModuleSubdir(relativePath string) string {
	relativePath = filepath.ToSlash(strings.TrimSpace(relativePath))
	relativePath = strings.TrimPrefix(relativePath, "./")
	relativePath = strings.Trim(relativePath, "/")
	if relativePath == "" || relativePath == "." {
		return "."
	}
	return relativePath
}

// repoRoot walks up from the current working directory to find the Hylla repo root.
func repoRoot(t *testing.T) string {
	t.Helper()

	cwd, err := os.Getwd()
	if err == nil {
		if root := findNearestHyllaRepoRoot(cwd); root != "" {
			return root
		}
	}

	if root := repoRootFromCaller(); root != "" {
		return root
	}

	if err != nil {
		t.Fatalf("repo root not found: getwd: %v", err)
	}
	t.Fatalf("repo root not found from %s", cwd)
	return ""
}

// repoRootFromCaller resolves the Hylla repo root from this source file location.
func repoRootFromCaller() string {
	if _, file, _, ok := runtime.Caller(0); ok {
		if root := findNearestHyllaRepoRoot(filepath.Dir(file)); root != "" {
			return root
		}
	}
	return ""
}

// findNearestHyllaRepoRoot walks upward to locate the nearest Hylla repo root markers.
func findNearestHyllaRepoRoot(start string) string {
	start = strings.TrimSpace(start)
	if start == "" {
		return ""
	}
	path := start
	for {
		if isHyllaRepoRoot(path) {
			return path
		}
		parent := filepath.Dir(path)
		if parent == path {
			return ""
		}
		path = parent
	}
}

// isHyllaRepoRoot reports whether the directory has the tracked Hylla root markers.
func isHyllaRepoRoot(path string) bool {
	if !fileExists(filepath.Join(path, "go.mod")) {
		return false
	}
	if fileExists(filepath.Join(path, "magefile.go")) {
		return true
	}
	if fileExists(filepath.Join(path, "magefiles", "magefile.go")) {
		return true
	}
	return false
}

// fileExists reports whether the file exists.
func fileExists(path string) bool {
	_, err := os.Stat(path)
	return err == nil
}

// runGit executes a git command and returns its stdout.
func runGit(repoPath string, args ...string) (string, error) {
	cmd := exec.Command("git", append([]string{"-C", repoPath}, args...)...)
	var stdout bytes.Buffer
	var stderr bytes.Buffer
	cmd.Stdout = &stdout
	cmd.Stderr = &stderr
	if err := cmd.Run(); err != nil {
		return "", fmt.Errorf("git %s: %v (%s)", strings.Join(args, " "), err, strings.TrimSpace(stderr.String()))
	}
	return stdout.String(), nil
}
