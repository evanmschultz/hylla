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
		"child": "summary",
	})
	if prompt == "" {
		t.Fatalf("expected prompt output")
	}
	if !containsAll(prompt, []string{"Output rules:", "Examples (valid JSON):", "schema-here"}) {
		t.Fatalf("expected prompt to include output rules, examples, and schema")
	}
	if !strings.Contains(prompt, "important_comments[].type") {
		t.Fatalf("expected enum guidance in prompt")
	}
}

// TestBuildContainerPrompt_NoContext verifies output rules are present when no context exists.
func TestBuildContainerPrompt_NoContext(t *testing.T) {
	prompt := buildContainerPrompt(core.EnrichmentNodeProject, "example/project", "", "schema-here", nil)
	if prompt == "" {
		t.Fatalf("expected prompt output")
	}
	if !containsAll(prompt, []string{"Output rules:", "Examples (valid JSON):", "schema-here"}) {
		t.Fatalf("expected prompt to include output rules, examples, and schema")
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
