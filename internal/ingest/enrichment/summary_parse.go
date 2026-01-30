// Package enrichment orchestrates LLM summaries and embeddings after structural ingest.
package enrichment

import (
	"encoding/json"
	"fmt"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
)

// parseSummaryPayload parses and normalizes the structured summary response.
func parseSummaryPayload(raw string) (summaryPayload, error) {
	payload := summaryPayload{}
	text := strings.TrimSpace(raw)
	if text == "" {
		return payload, fmt.Errorf("summary payload is empty")
	}
	if err := json.Unmarshal([]byte(text), &payload); err != nil {
		extracted := extractJSON(text)
		if extracted == "" {
			return payload, fmt.Errorf("parse structured summary: %w", err)
		}
		if err := json.Unmarshal([]byte(extracted), &payload); err != nil {
			return payload, fmt.Errorf("parse structured summary: %w", err)
		}
	}
	payload.Summary = strings.TrimSpace(payload.Summary)
	if payload.Summary == "" {
		return payload, fmt.Errorf("summary is empty")
	}
	payload.DocstringAccuracy = normalizeDocstringAccuracy(payload.DocstringAccuracy)
	payload.DocstringCompleteness = normalizeDocstringCompleteness(payload.DocstringCompleteness)
	payload.ImportantComments = normalizeImportantComments(payload.ImportantComments)
	return payload, nil
}

// extractJSON attempts to pull the first JSON object from text.
func extractJSON(text string) string {
	start := strings.Index(text, "{")
	end := strings.LastIndex(text, "}")
	if start == -1 || end == -1 || end <= start {
		return ""
	}
	return text[start : end+1]
}

// normalizeDocstringAccuracy coerces a raw value into a known enum.
func normalizeDocstringAccuracy(value core.DocstringAccuracy) core.DocstringAccuracy {
	switch value {
	case core.DocstringAccuracyAccurate,
		core.DocstringAccuracyPartiallyAccurate,
		core.DocstringAccuracyInaccurate,
		core.DocstringAccuracyNotApplicable:
		return value
	default:
		return core.DocstringAccuracyUnknown
	}
}

// normalizeDocstringCompleteness coerces a raw value into a known enum.
func normalizeDocstringCompleteness(value core.DocstringCompleteness) core.DocstringCompleteness {
	switch value {
	case core.DocstringCompletenessComplete,
		core.DocstringCompletenessPartial,
		core.DocstringCompletenessMissing,
		core.DocstringCompletenessNotApplicable:
		return value
	default:
		return core.DocstringCompletenessUnknown
	}
}

// normalizeImportantComments sanitizes comment entries and drops empty rows.
func normalizeImportantComments(comments []core.ImportantComment) []core.ImportantComment {
	if len(comments) == 0 {
		return nil
	}
	out := make([]core.ImportantComment, 0, len(comments))
	for _, comment := range comments {
		text := strings.TrimSpace(comment.Text)
		if text == "" {
			continue
		}
		comment.Text = text
		comment.Type = normalizeCommentType(comment.Type)
		if comment.Line < 0 {
			comment.Line = 0
		}
		if comment.Column < 0 {
			comment.Column = 0
		}
		out = append(out, comment)
	}
	return out
}

// normalizeCommentType maps a raw type to a supported enum value.
func normalizeCommentType(value core.ImportantCommentType) core.ImportantCommentType {
	switch strings.ToLower(strings.TrimSpace(string(value))) {
	case string(core.ImportantCommentTodo):
		return core.ImportantCommentTodo
	case string(core.ImportantCommentFixme):
		return core.ImportantCommentFixme
	case string(core.ImportantCommentDeprecated):
		return core.ImportantCommentDeprecated
	case string(core.ImportantCommentWarning):
		return core.ImportantCommentWarning
	case string(core.ImportantCommentNote):
		return core.ImportantCommentNote
	default:
		return core.ImportantCommentOther
	}
}

// importantCommentTypes derives the indexed comment types for storage.
func importantCommentTypes(comments []core.ImportantComment) []string {
	if len(comments) == 0 {
		return nil
	}
	seen := make(map[string]struct{})
	types := make([]string, 0, len(comments))
	for _, comment := range comments {
		typ := strings.TrimSpace(string(comment.Type))
		if typ == "" {
			continue
		}
		if _, ok := seen[typ]; ok {
			continue
		}
		seen[typ] = struct{}{}
		types = append(types, typ)
	}
	return types
}

// fallbackSummaryPayload builds a best-effort payload from raw text.
func fallbackSummaryPayload(text string) summaryPayload {
	return summaryPayload{
		Summary:               strings.TrimSpace(text),
		DocstringAccuracy:     core.DocstringAccuracyUnknown,
		DocstringCompleteness: core.DocstringCompletenessUnknown,
		ImportantComments:     nil,
	}
}
