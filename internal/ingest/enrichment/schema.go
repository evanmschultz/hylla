// Package enrichment orchestrates LLM summaries and embeddings after structural ingest.
package enrichment

import (
	"encoding/json"
	"fmt"

	"github.com/evanmschultz/hylla/internal/core"
)

// summaryPayload captures the structured JSON response expected from the LLM.
type summaryPayload struct {
	Summary               string                     `json:"summary"`
	DocstringAccuracy     core.DocstringAccuracy     `json:"docstring_accuracy"`
	DocstringCompleteness core.DocstringCompleteness `json:"docstring_completeness"`
	ImportantComments     []core.ImportantComment    `json:"important_comments"`
}

// summarySchema defines the structured output schema for summaries.
func summarySchema() core.StructuredOutputSchema {
	return core.StructuredOutputSchema{
		Name:        "hylla_code_summary_v1",
		Description: "Structured summary output for code nodes, including docstring evaluation and important comments.",
		Properties: map[string]any{
			"summary": map[string]any{
				"type":        "string",
				"description": "Concise summary of the node's behavior and purpose.",
			},
			"docstring_accuracy": map[string]any{
				"type": "string",
				"enum": []string{
					string(core.DocstringAccuracyAccurate),
					string(core.DocstringAccuracyPartiallyAccurate),
					string(core.DocstringAccuracyInaccurate),
					string(core.DocstringAccuracyNotApplicable),
				},
				"description": "How accurate the docstring is relative to the code.",
			},
			"docstring_completeness": map[string]any{
				"type": "string",
				"enum": []string{
					string(core.DocstringCompletenessComplete),
					string(core.DocstringCompletenessPartial),
					string(core.DocstringCompletenessMissing),
					string(core.DocstringCompletenessNotApplicable),
				},
				"description": "How complete the docstring is relative to the code.",
			},
			"important_comments": map[string]any{
				"type": "array",
				"items": map[string]any{
					"type": "object",
					"properties": map[string]any{
						"type": map[string]any{
							"type": "string",
							"enum": []string{
								string(core.ImportantCommentTodo),
								string(core.ImportantCommentFixme),
								string(core.ImportantCommentDeprecated),
								string(core.ImportantCommentWarning),
								string(core.ImportantCommentNote),
								string(core.ImportantCommentOther),
							},
							"description": "Categorized comment signal.",
						},
						"text": map[string]any{
							"type":        "string",
							"description": "Raw comment text.",
						},
						"line": map[string]any{
							"type":        "integer",
							"description": "1-based line number when known; use 0 if unknown.",
						},
						"col": map[string]any{
							"type":        "integer",
							"description": "1-based column number when known; use 0 if unknown.",
						},
					},
					"required":             []string{"type", "text", "line", "col"},
					"additionalProperties": false,
				},
				"description": "Structured list of important comments (TODO, warnings, etc).",
			},
		},
		Required: []string{
			"summary",
			"docstring_accuracy",
			"docstring_completeness",
			"important_comments",
		},
		Strict: true,
	}
}

// summarySchemaText renders the JSON schema for prompt inclusion.
func summarySchemaText(schema core.StructuredOutputSchema) (string, error) {
	raw, err := json.MarshalIndent(schema.JSONSchemaObject(), "", "  ")
	if err != nil {
		return "", fmt.Errorf("marshal summary schema: %w", err)
	}
	return string(raw), nil
}
