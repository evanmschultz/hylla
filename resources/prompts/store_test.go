// Package prompts provides tests for the prompt template store.
package prompts

import "testing"

// TestTemplateStore_Render verifies block template rendering.
func TestTemplateStore_Render(t *testing.T) {
	store, err := NewTemplateStore()
	if err != nil {
		t.Fatalf("new template store: %v", err)
	}
	prompt, err := store.RenderBlockPrompt("func", PromptData{
		ID:        "example.Func",
		BlockKind: "func",
		Content:   "func Example() {}",
		VersionContext: []PromptContext{
			{ID: "go_version", Summary: "go1.26.0"},
		},
		Context: []PromptContext{
			{ID: "dep.A", Summary: "does a thing"},
		},
		ExternalDocs: []PromptContext{
			{ID: "fmt.Sprintf", Summary: "formats strings"},
		},
		SummarySchema: "Return plain text.",
	})
	if err != nil {
		t.Fatalf("render prompt: %v", err)
	}
	if prompt == "" {
		t.Fatalf("expected prompt output")
	}
	if !containsAll(prompt, []string{"Focus:", "Version context:", "go_version: go1.26.0"}) {
		t.Fatalf("expected prompt to include focus and version context")
	}
}
