// Package enrichment orchestrates LLM summaries and embeddings after structural ingest.
package enrichment

import (
	"os"
	"path/filepath"
	"testing"
)

// TestResolveFailureArtifactDir_UsesRepoRootFromNestedModule verifies failure artifacts land under the repo-root .hylla directory from nested module directories.
func TestResolveFailureArtifactDir_UsesRepoRootFromNestedModule(t *testing.T) {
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
	originalDir, err := os.Getwd()
	if err != nil {
		t.Fatalf("getwd: %v", err)
	}
	if err := os.Chdir(workingDir); err != nil {
		t.Fatalf("chdir working dir: %v", err)
	}
	t.Cleanup(func() {
		if chdirErr := os.Chdir(originalDir); chdirErr != nil {
			t.Fatalf("restore wd: %v", chdirErr)
		}
	})

	got, err := resolveFailureArtifactDir(summaryFailureArtifactDir)
	if err != nil {
		t.Fatalf("resolveFailureArtifactDir: %v", err)
	}
	if resolvedRepoRoot, err := filepath.EvalSymlinks(repoRoot); err == nil {
		repoRoot = resolvedRepoRoot
	}
	want := filepath.Join(repoRoot, summaryFailureArtifactDir)
	if got != want {
		t.Fatalf("resolveFailureArtifactDir(%q) = %q, want %q", summaryFailureArtifactDir, got, want)
	}
}
