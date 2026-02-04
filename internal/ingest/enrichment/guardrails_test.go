// Package enrichment orchestrates LLM summaries and embeddings after structural ingest.
package enrichment

import (
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestEnforceDocstringEvaluation_EmptyDocstring verifies empty docstrings force not_applicable values.
func TestEnforceDocstringEvaluation_EmptyDocstring(t *testing.T) {
	accuracy, completeness := enforceDocstringEvaluation("", core.DocstringAccuracyAccurate, core.DocstringCompletenessComplete)
	if accuracy != core.DocstringAccuracyNotApplicable {
		t.Fatalf("expected accuracy not_applicable, got %q", accuracy)
	}
	if completeness != core.DocstringCompletenessNotApplicable {
		t.Fatalf("expected completeness not_applicable, got %q", completeness)
	}
}

// TestEnforceDocstringEvaluation_PresentDocstringNotApplicable verifies not_applicable is corrected when a docstring exists.
func TestEnforceDocstringEvaluation_PresentDocstringNotApplicable(t *testing.T) {
	accuracy, completeness := enforceDocstringEvaluation("doc", core.DocstringAccuracyNotApplicable, core.DocstringCompletenessNotApplicable)
	if accuracy != core.DocstringAccuracyUnknown {
		t.Fatalf("expected accuracy unknown, got %q", accuracy)
	}
	if completeness != core.DocstringCompletenessUnknown {
		t.Fatalf("expected completeness unknown, got %q", completeness)
	}
}

// TestFilterImportantCommentsBySource verifies comment filtering against source text.
func TestFilterImportantCommentsBySource(t *testing.T) {
	comments := []core.ImportantComment{
		{Type: core.ImportantCommentTodo, Text: "TODO: wire retry"},
		{Type: core.ImportantCommentNote, Text: "This is not in source"},
	}
	source := "// TODO: wire retry\nfunc Do() {}"
	filtered := filterImportantCommentsBySource(comments, source)
	if len(filtered) != 1 {
		t.Fatalf("expected 1 comment, got %d", len(filtered))
	}
	if filtered[0].Text != "TODO: wire retry" {
		t.Fatalf("unexpected comment text: %q", filtered[0].Text)
	}
}
