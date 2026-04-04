// Package cli provides tests for repo-level summary document helpers.
package cli

import (
	"encoding/json"
	"os"
	"path/filepath"
	"testing"
)

// TestLoadRepoSummaryDocs_PrefersReadmeAndCollectsOtherMarkdown verifies repo-doc loading keeps README separate from other top-level markdown docs.
func TestLoadRepoSummaryDocs_PrefersReadmeAndCollectsOtherMarkdown(t *testing.T) {
	t.Parallel()

	repoRoot := t.TempDir()
	files := map[string]string{
		"README.md":       "# Example\n\nPrimary product docs.",
		"ARCHITECTURE.md": "Architecture context.",
		"PLAN.md":         "Plan context.",
		"notes.txt":       "ignored",
	}
	for name, body := range files {
		if err := os.WriteFile(filepath.Join(repoRoot, name), []byte(body), 0o600); err != nil {
			t.Fatalf("write %s: %v", name, err)
		}
	}

	docs, err := loadRepoSummaryDocs(repoRoot)
	if err != nil {
		t.Fatalf("loadRepoSummaryDocs: %v", err)
	}
	if docs.ReadmeMarkdown != "# Example\n\nPrimary product docs." {
		t.Fatalf("ReadmeMarkdown = %q", docs.ReadmeMarkdown)
	}

	var topDocs map[string]string
	if err := json.Unmarshal([]byte(docs.TopLevelMarkdownDocs), &topDocs); err != nil {
		t.Fatalf("json.Unmarshal top-level docs: %v", err)
	}
	if len(topDocs) != 2 {
		t.Fatalf("expected two top-level markdown docs, got %#v", topDocs)
	}
	if topDocs["ARCHITECTURE.md"] != "Architecture context." {
		t.Fatalf("ARCHITECTURE.md = %q", topDocs["ARCHITECTURE.md"])
	}
	if topDocs["PLAN.md"] != "Plan context." {
		t.Fatalf("PLAN.md = %q", topDocs["PLAN.md"])
	}
}

// TestApplyRepoSummaryDocs_StoresLoadedMarkdown verifies repo-doc helpers populate one ingest metadata update.
func TestApplyRepoSummaryDocs_StoresLoadedMarkdown(t *testing.T) {
	t.Parallel()

	repoRoot := t.TempDir()
	if err := os.WriteFile(filepath.Join(repoRoot, "README.md"), []byte("Readme body"), 0o600); err != nil {
		t.Fatalf("write README: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "ARCHITECTURE.md"), []byte("Architecture body"), 0o600); err != nil {
		t.Fatalf("write ARCHITECTURE.md: %v", err)
	}

	update := repoIngestUpdate{}
	if err := applyRepoSummaryDocs(&update, repoRoot); err != nil {
		t.Fatalf("applyRepoSummaryDocs: %v", err)
	}
	if !update.RepoSummaryDocsLoaded {
		t.Fatalf("expected RepoSummaryDocsLoaded to be true")
	}
	if update.ReadmeMarkdown != "Readme body" {
		t.Fatalf("ReadmeMarkdown = %q", update.ReadmeMarkdown)
	}
	if update.TopLevelMarkdownDocs == "" {
		t.Fatalf("expected TopLevelMarkdownDocs to be populated")
	}
}
