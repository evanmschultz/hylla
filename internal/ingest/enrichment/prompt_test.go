// Package enrichment provides tests for prompt rendering helpers.
package enrichment

import (
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestBuildContainerPrompt_WithContext verifies output rules are present when context exists.
func TestBuildContainerPrompt_WithContext(t *testing.T) {
	prompt := buildContainerPrompt(core.EnrichmentNodePackage, "example/pkg", "doc", "schema-here", map[string]string{
		"go_version": "go1.26.0",
	}, map[string]string{
		"child": "summary",
	}, nil)
	if prompt == "" {
		t.Fatalf("expected prompt output")
	}
	if !containsAll(prompt, []string{"Output rules:", "Examples (valid JSON):", "schema-here"}) {
		t.Fatalf("expected prompt to include output rules, examples, and schema")
	}
	if !strings.Contains(prompt, "important_comments[].type") {
		t.Fatalf("expected enum guidance in prompt")
	}
	if !containsAll(prompt, []string{"Focus:", "Version context:", "go_version: go1.26.0", "Child summaries:", "child: summary", "Do not output placeholder text", "package summary wrapper call"}) {
		t.Fatalf("expected package prompt to include child context")
	}
}

// TestBuildContainerPrompt_NoContext verifies output rules are present when no context exists.
func TestBuildContainerPrompt_NoContext(t *testing.T) {
	prompt := buildContainerPrompt(core.EnrichmentNodeProject, "example/project", "", "schema-here", nil, nil, &core.ArtifactMetadata{
		ArtifactRef:     core.ArtifactRef{ArtifactID: "example/project", Branch: "main"},
		LatestTag:       "v1.2.3",
		ReadmeMarkdown:  "# Example\n\nProject docs.",
		ModuleVersion:   "v1.2.3",
		GitDescribe:     "v1.2.3",
		CurrentSnapshot: 3,
	})
	if prompt == "" {
		t.Fatalf("expected prompt output")
	}
	if !containsAll(prompt, []string{"Output rules:", "Examples (valid JSON):", "schema-here"}) {
		t.Fatalf("expected prompt to include output rules, examples, and schema")
	}
	if !strings.Contains(prompt, "README.md:") {
		t.Fatalf("expected project prompt to include repo docs")
	}
	if !containsAll(prompt, []string{"Focus:", "Version context:", "Repo metadata:", "Project docstring (supporting context only", "Child package summaries:", "Do not describe the root package", "Do not output placeholder text"}) {
		t.Fatalf("expected project prompt sections, got:\n%s", prompt)
	}
}

// TestBuildContainerPrompt_ProjectRepoDocs verifies project prompts include additional top-level markdown docs.
func TestBuildContainerPrompt_ProjectRepoDocs(t *testing.T) {
	t.Parallel()

	prompt := buildContainerPrompt(core.EnrichmentNodeProject, "example/project", "helper package docs", "schema-here", map[string]string{
		"go_version": "go1.26.0",
	}, map[string]string{
		"example/project/pkg": "package summary",
	}, &core.ArtifactMetadata{
		ArtifactRef:          core.ArtifactRef{ArtifactID: "example/project", Branch: "main"},
		CurrentSnapshot:      4,
		TargetCommit:         "deadbeef",
		LastProcessedCommit:  "deadbeef",
		LastStructuralCommit: "deadbeef",
		LatestTag:            "v1.2.3",
		ModuleVersion:        "v1.2.3",
		GitDescribe:          "v1.2.3-0-gdeadbeef",
		ReadmeMarkdown:       "# Example\n\nRepo readme.",
		TopLevelMarkdownDocs: `{"ARCHITECTURE.md":"Project architecture.","PLAN.md":"Implementation plan."}`,
	})

	if !containsAll(prompt, []string{"Version context:", "go_version: go1.26.0", "ARCHITECTURE.md:", "PLAN.md:", "Repo readme.", "target_commit: deadbeef"}) {
		t.Fatalf("expected project prompt to include repo docs and metadata, got:\n%s", prompt)
	}
}

// TestSummarySchema_ImportantCommentsShape verifies important comment fields omit positional data.
func TestSummarySchema_ImportantCommentsShape(t *testing.T) {
	schema := summarySchema()
	props, ok := schema.Properties["important_comments"].(map[string]any)
	if !ok {
		t.Fatalf("expected important_comments schema")
	}
	items, ok := props["items"].(map[string]any)
	if !ok {
		t.Fatalf("expected items schema")
	}
	itemProps, ok := items["properties"].(map[string]any)
	if !ok {
		t.Fatalf("expected item properties")
	}
	if _, ok := itemProps["line"]; ok {
		t.Fatalf("expected line to be omitted")
	}
	if _, ok := itemProps["col"]; ok {
		t.Fatalf("expected col to be omitted")
	}
	required, ok := items["required"].([]string)
	if !ok {
		t.Fatalf("expected required list")
	}
	if len(required) != 2 || required[0] != "type" || required[1] != "text" {
		t.Fatalf("unexpected required fields: %v", required)
	}
}

// containsAll reports whether all substrings appear in the target.
func containsAll(target string, parts []string) bool {
	for _, part := range parts {
		if part == "" {
			continue
		}
		if !strings.Contains(target, part) {
			return false
		}
	}
	return true
}
