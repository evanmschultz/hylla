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
}
