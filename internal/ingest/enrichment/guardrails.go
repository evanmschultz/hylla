// Package enrichment orchestrates LLM summaries and embeddings after structural ingest.
package enrichment

import (
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
)

// enforceDocstringEvaluation aligns docstring evaluation enums with docstring presence.
func enforceDocstringEvaluation(docstring string, accuracy core.DocstringAccuracy, completeness core.DocstringCompleteness) (core.DocstringAccuracy, core.DocstringCompleteness) {
	if strings.TrimSpace(docstring) == "" {
		return core.DocstringAccuracyNotApplicable, core.DocstringCompletenessNotApplicable
	}
	if accuracy == core.DocstringAccuracyNotApplicable {
		accuracy = core.DocstringAccuracyUnknown
	}
	if completeness == core.DocstringCompletenessNotApplicable {
		completeness = core.DocstringCompletenessUnknown
	}
	return accuracy, completeness
}

// filterImportantCommentsBySource keeps only comment entries that appear in the provided sources.
func filterImportantCommentsBySource(comments []core.ImportantComment, sources ...string) []core.ImportantComment {
	if len(comments) == 0 {
		return nil
	}
	haystack := normalizeMatchText(strings.Join(sources, "\n"))
	if haystack == "" {
		return nil
	}
	out := make([]core.ImportantComment, 0, len(comments))
	for _, comment := range comments {
		needle := normalizeMatchText(comment.Text)
		if needle == "" {
			continue
		}
		if !strings.Contains(haystack, needle) {
			continue
		}
		out = append(out, comment)
	}
	if len(out) == 0 {
		return nil
	}
	return out
}

// normalizeMatchText lowercases and collapses whitespace for substring matching.
func normalizeMatchText(text string) string {
	fields := strings.Fields(strings.ToLower(text))
	return strings.Join(fields, " ")
}
