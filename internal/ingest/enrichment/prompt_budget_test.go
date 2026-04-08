// Package enrichment provides tests for prompt budget helpers.
package enrichment

import "testing"

// TestPromptTokenLimit_Percent verifies the 70 percent prompt limit calculation.
func TestPromptTokenLimit_Percent(t *testing.T) {
	limit, err := promptTokenLimit(100)
	if err != nil {
		t.Fatalf("promptTokenLimit: %v", err)
	}
	if limit != 70 {
		t.Fatalf("expected 70, got %d", limit)
	}
}

// TestBuildPromptExternalDocs_TrimsDocstrings verifies docstring trimming preserves names.
func TestBuildPromptExternalDocs_TrimsDocstrings(t *testing.T) {
	docstrings := map[string]string{
		"fmt/Println":                "Println formats output.",
		"github.com/acme/pkg/Fn":     "Fn does work.",
		"github.com/acme/ignored/Fn": "ignored",
	}
	deps := dependencySets{
		Stdlib: map[string]struct{}{
			"fmt": {},
		},
		ThirdParty: map[string]struct{}{
			"github.com/acme/pkg": {},
		},
	}
	trimStdlib := buildPromptExternalDocs(docstrings, deps, false, true)
	if trimStdlib["fmt/Println"] != "" {
		t.Fatalf("expected stdlib docstring to be trimmed")
	}
	if trimStdlib["github.com/acme/pkg/Fn"] == "" {
		t.Fatalf("expected third-party docstring to remain")
	}
	if _, ok := trimStdlib["fmt"]; !ok {
		t.Fatalf("expected stdlib dependency name to be preserved")
	}
	if _, ok := trimStdlib["github.com/acme/pkg"]; !ok {
		t.Fatalf("expected third-party dependency name to be preserved")
	}
	if _, ok := trimStdlib["github.com/acme/ignored/Fn"]; ok {
		t.Fatalf("expected unmatched docstring to stay out of prompt context")
	}

	trimAll := buildPromptExternalDocs(docstrings, deps, false, false)
	if trimAll["fmt/Println"] != "" {
		t.Fatalf("expected stdlib docstring to be trimmed in full")
	}
	if trimAll["github.com/acme/pkg/Fn"] != "" {
		t.Fatalf("expected third-party docstring to be trimmed in full")
	}
}
