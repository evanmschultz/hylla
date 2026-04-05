// Package prompts provides tests for repair prompt rendering.
package prompts

import (
	"strings"
	"testing"
)

// TestRenderSummaryRepairPrompt verifies repair prompt rendering includes key fields.
func TestRenderSummaryRepairPrompt(t *testing.T) {
	prompt, err := RenderSummaryRepairPrompt(RepairPromptData{
		Error:         "missing required field",
		RawText:       `{"summary":"oops"}`,
		SummarySchema: "{\"type\":\"object\"}",
	})
	if err != nil {
		t.Fatalf("render repair prompt: %v", err)
	}
	if prompt == "" {
		t.Fatalf("expected non-empty prompt")
	}
	if !containsAll(prompt, []string{"missing required field", "\"summary\"", "{\"type\":\"object\"}", "Preserve the original meaning", "smallest valid change"}) {
		t.Fatalf("expected prompt to include error, raw text, and schema")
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
