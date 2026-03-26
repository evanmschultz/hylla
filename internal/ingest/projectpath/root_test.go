// Package projectpath resolves repo-root-scoped filesystem paths for local Hylla runtime data.
package projectpath

import (
	"os"
	"path/filepath"
	"testing"
)

// TestResolveProjectRoot_EmptyConfigUsesRepoRoot verifies empty config fallback prefers the repo root over a nested module directory.
func TestResolveProjectRoot_EmptyConfigUsesRepoRoot(t *testing.T) {
	repoRoot := t.TempDir()
	if err := os.MkdirAll(filepath.Join(repoRoot, ".git"), 0o755); err != nil {
		t.Fatalf("mkdir .git: %v", err)
	}
	nestedModuleRoot := filepath.Join(repoRoot, "internal", "ingest")
	workingDir := filepath.Join(nestedModuleRoot, "pkg")
	if err := os.MkdirAll(workingDir, 0o755); err != nil {
		t.Fatalf("mkdir working dir: %v", err)
	}
	if err := os.WriteFile(filepath.Join(nestedModuleRoot, "go.mod"), []byte("module example.com/nested\n"), 0o600); err != nil {
		t.Fatalf("write nested go.mod: %v", err)
	}
	restoreWorkingDir(t, workingDir)

	got, err := ResolveProjectRoot("")
	if err != nil {
		t.Fatalf("ResolveProjectRoot: %v", err)
	}
	if resolvedRepoRoot, err := filepath.EvalSymlinks(repoRoot); err == nil {
		repoRoot = resolvedRepoRoot
	}
	if got != repoRoot {
		t.Fatalf("ResolveProjectRoot(\"\") = %q, want %q", got, repoRoot)
	}
}

// TestResolveProjectRoot_ConfigPathUsesHyllaParent verifies .hylla config paths resolve to the project root.
func TestResolveProjectRoot_ConfigPathUsesHyllaParent(t *testing.T) {
	projectRoot := t.TempDir()
	configPath := filepath.Join(projectRoot, ".hylla", "config.toml")

	got, err := ResolveProjectRoot(configPath)
	if err != nil {
		t.Fatalf("ResolveProjectRoot: %v", err)
	}
	if got != projectRoot {
		t.Fatalf("ResolveProjectRoot(%q) = %q, want %q", configPath, got, projectRoot)
	}
}

// restoreWorkingDir switches into the provided directory and restores the original directory on cleanup.
func restoreWorkingDir(t *testing.T, dir string) {
	t.Helper()

	originalDir, err := os.Getwd()
	if err != nil {
		t.Fatalf("getwd: %v", err)
	}
	if err := os.Chdir(dir); err != nil {
		t.Fatalf("chdir %q: %v", dir, err)
	}
	t.Cleanup(func() {
		if chdirErr := os.Chdir(originalDir); chdirErr != nil {
			t.Fatalf("restore wd: %v", chdirErr)
		}
	})
}
