// Package llm provides tests for structured model allowlist helpers.
package llm

import "testing"

// TestLoadStructuredModelAllowlist verifies the embedded allowlist loads.
func TestLoadStructuredModelAllowlist(t *testing.T) {
	allowlist, err := LoadStructuredModelAllowlist()
	if err != nil {
		t.Fatalf("load allowlist: %v", err)
	}
	if len(allowlist.Models) == 0 {
		t.Fatalf("expected structured model allowlist to have entries")
	}
	allowed := false
	contextWindow := 0
	for _, entry := range allowlist.Models {
		if entry.ProviderType == "openai" && entry.ModelID == "gpt-4o-mini-2024-07-18" {
			allowed = true
			contextWindow = entry.ContextWindow
			break
		}
	}
	if !allowed {
		t.Fatalf("expected openai gpt-4o-mini-2024-07-18 to be allowlisted")
	}
	if contextWindow <= 0 {
		t.Fatalf("expected allowlisted model to include context_window")
	}
}

// TestMatchStructuredModel_Exact verifies exact model ID matching.
func TestMatchStructuredModel_Exact(t *testing.T) {
	allowlist := StructuredModelAllowlist{
		Models: []StructuredModel{
			{ProviderType: "openai", ModelID: "gpt-4o-mini-2024-07-18"},
		},
	}
	if _, ok := MatchStructuredModel("openai", "gpt-4o-mini-2024-07-18", allowlist); !ok {
		t.Fatalf("expected exact model match to succeed")
	}
	if _, ok := MatchStructuredModel("openai", "gpt-4o-mini", allowlist); ok {
		t.Fatalf("expected exact model match to fail for other model")
	}
}

// TestMatchStructuredModel_Prefix verifies wildcard prefix matching.
func TestMatchStructuredModel_Prefix(t *testing.T) {
	allowlist := StructuredModelAllowlist{
		Models: []StructuredModel{
			{ProviderType: "openrouter", ModelID: "openai/gpt-4o*"},
		},
	}
	if _, ok := MatchStructuredModel("openrouter", "openai/gpt-4o-2024-08-06", allowlist); !ok {
		t.Fatalf("expected prefix match to succeed")
	}
	if _, ok := MatchStructuredModel("openrouter", "openai/gpt-3.5-turbo", allowlist); ok {
		t.Fatalf("expected prefix match to fail for other model")
	}
}

// TestMatchStructuredModel_Errors verifies empty inputs do not match.
func TestMatchStructuredModel_Errors(t *testing.T) {
	allowlist := StructuredModelAllowlist{
		Models: []StructuredModel{
			{ProviderType: "openai", ModelID: "*"},
		},
	}
	if _, ok := MatchStructuredModel("", "gpt-4o", allowlist); ok {
		t.Fatalf("expected empty provider type to fail")
	}
	if _, ok := MatchStructuredModel("openai", "", allowlist); ok {
		t.Fatalf("expected empty model id to fail")
	}
	if _, ok := MatchStructuredModel("openai", "gpt-4o", allowlist); !ok {
		t.Fatalf("expected wildcard model to match")
	}
}
