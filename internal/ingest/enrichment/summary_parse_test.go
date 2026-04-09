// Package enrichment provides tests for structured summary parsing.
package enrichment

import (
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestParseSummaryPayload_Normalizes verifies enum and comment normalization.
func TestParseSummaryPayload_Normalizes(t *testing.T) {
	raw := `{
  "summary": "ok",
  "docstring_accuracy": "accurate",
  "docstring_completeness": "partial",
  "important_comments": [
    {"type": "TODO", "text": "fix this", "line": 2, "col": 3},
    {"type": "weird", "text": "note"}
  ]
}`
	payload, err := parseSummaryPayload(raw)
	if err != nil {
		t.Fatalf("parse summary payload: %v", err)
	}
	if payload.DocstringAccuracy != core.DocstringAccuracyAccurate {
		t.Fatalf("expected accurate, got %s", payload.DocstringAccuracy)
	}
	if payload.DocstringCompleteness != core.DocstringCompletenessPartial {
		t.Fatalf("expected partial, got %s", payload.DocstringCompleteness)
	}
	if len(payload.ImportantComments) != 2 {
		t.Fatalf("expected 2 comments, got %d", len(payload.ImportantComments))
	}
	if payload.ImportantComments[0].Type != core.ImportantCommentTodo {
		t.Fatalf("expected todo, got %s", payload.ImportantComments[0].Type)
	}
	if payload.ImportantComments[1].Type != core.ImportantCommentOther {
		t.Fatalf("expected other, got %s", payload.ImportantComments[1].Type)
	}
}

// TestParseSummaryPayload_ExtractsJSON verifies JSON extraction from mixed text.
func TestParseSummaryPayload_ExtractsJSON(t *testing.T) {
	raw := "prefix {\"summary\":\"ok\",\"docstring_accuracy\":\"not_applicable\",\"docstring_completeness\":\"not_applicable\",\"important_comments\":[]} suffix"
	payload, err := parseSummaryPayload(raw)
	if err != nil {
		t.Fatalf("parse summary payload: %v", err)
	}
	if payload.Summary != "ok" {
		t.Fatalf("expected summary ok, got %q", payload.Summary)
	}
}

// TestValidateStructuredSummaryPayload_RejectsPlaceholderContainer verifies container placeholder text retries.
func TestValidateStructuredSummaryPayload_RejectsPlaceholderContainer(t *testing.T) {
	t.Parallel()

	err := validateStructuredSummaryPayload(core.EnrichmentNodePackage, summaryPayload{Summary: "placeholder"})
	if err == nil {
		t.Fatalf("expected placeholder summary to be rejected")
	}
}

// TestValidateStructuredSummaryPayload_RejectsProjectPackageScope verifies project summaries cannot collapse to one package.
func TestValidateStructuredSummaryPayload_RejectsProjectPackageScope(t *testing.T) {
	t.Parallel()

	err := validateStructuredSummaryPayload(core.EnrichmentNodeProject, summaryPayload{Summary: "The root package defines Mage tasks for repository maintenance."})
	if err == nil {
		t.Fatalf("expected root-package project summary to be rejected")
	}
}
