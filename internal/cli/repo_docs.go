// Package cli wires CLI commands to application services.
package cli

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"strings"
)

const maxStoredTopLevelMarkdownDocs = 8

// repoSummaryDocs captures repo-level markdown context for project summaries.
type repoSummaryDocs struct {
	ReadmeMarkdown       string // ReadmeMarkdown stores the preferred top-level README markdown.
	TopLevelMarkdownDocs string // TopLevelMarkdownDocs stores JSON-encoded non-README top-level markdown docs.
}

// loadRepoSummaryDocs collects top-level markdown docs for artifact-level summary context.
func loadRepoSummaryDocs(repoRoot string) (repoSummaryDocs, error) {
	repoRoot = strings.TrimSpace(repoRoot)
	if repoRoot == "" {
		return repoSummaryDocs{}, nil
	}
	entries, err := os.ReadDir(repoRoot)
	if err != nil {
		return repoSummaryDocs{}, fmt.Errorf("read repo root docs: %w", err)
	}
	docNames := make([]string, 0, len(entries))
	for _, entry := range entries {
		if entry.IsDir() {
			continue
		}
		name := strings.TrimSpace(entry.Name())
		if !strings.HasSuffix(strings.ToLower(name), ".md") {
			continue
		}
		docNames = append(docNames, name)
	}
	sort.Strings(docNames)
	if len(docNames) == 0 {
		return repoSummaryDocs{}, nil
	}
	readmeName := pickRepoReadme(docNames)
	otherDocs := make(map[string]string)
	result := repoSummaryDocs{}
	for _, name := range docNames {
		body, readErr := os.ReadFile(filepath.Join(repoRoot, name))
		if readErr != nil {
			return repoSummaryDocs{}, fmt.Errorf("read repo doc %q: %w", name, readErr)
		}
		markdown := strings.TrimSpace(string(body))
		if markdown == "" {
			continue
		}
		if name == readmeName {
			result.ReadmeMarkdown = markdown
			continue
		}
		if len(otherDocs) >= maxStoredTopLevelMarkdownDocs {
			continue
		}
		otherDocs[name] = markdown
	}
	if len(otherDocs) > 0 {
		raw, marshalErr := json.Marshal(otherDocs)
		if marshalErr != nil {
			return repoSummaryDocs{}, fmt.Errorf("marshal top-level markdown docs: %w", marshalErr)
		}
		result.TopLevelMarkdownDocs = string(raw)
	}
	return result, nil
}

// pickRepoReadme prefers conventional README filenames in stable order.
func pickRepoReadme(names []string) string {
	if len(names) == 0 {
		return ""
	}
	for _, candidate := range []string{"README.md", "Readme.md", "readme.md"} {
		for _, name := range names {
			if name == candidate {
				return name
			}
		}
	}
	return names[0]
}

// applyRepoSummaryDocs enriches one ingest metadata update with stored repo-doc context.
func applyRepoSummaryDocs(update *repoIngestUpdate, repoRoot string) error {
	if update == nil {
		return nil
	}
	docs, err := loadRepoSummaryDocs(repoRoot)
	if err != nil {
		return err
	}
	update.RepoSummaryDocsLoaded = true
	update.ReadmeMarkdown = docs.ReadmeMarkdown
	update.TopLevelMarkdownDocs = docs.TopLevelMarkdownDocs
	return nil
}
