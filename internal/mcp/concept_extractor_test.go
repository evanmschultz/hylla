package mcp

import (
	"context"
	"errors"
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/concept"
	"github.com/evanmschultz/hylla/internal/ports"
)

// conceptFakeModel is a ports.ChatModel double for the concept extractor: it
// captures the prompt it receives and returns a canned text/error.
type conceptFakeModel struct {
	gotPrompt string
	text      string
	err       error
}

func (m *conceptFakeModel) Generate(_ context.Context, prompt string) (string, error) {
	m.gotPrompt = prompt
	return m.text, m.err
}

// staticAssertChatModel confirms the fake satisfies ports.ChatModel.
var _ ports.ChatModel = (*conceptFakeModel)(nil)

func summaryNode(id string) ports.Node {
	var n ports.Node
	n.Core.ID = id
	n.Core.Kind = "code.Block"
	n.Core.Summary = "summary of " + id
	return n
}

func TestNewSamplingConceptExtractor_NilModel_Errors(t *testing.T) {
	t.Parallel()
	if _, err := newSamplingConceptExtractor(nil); err == nil {
		t.Fatal("newSamplingConceptExtractor(nil) = nil error, want fail-loud")
	}
}

func TestSamplingConceptExtractor_ExtractConcepts(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name      string
		text      string
		err       error
		nodes     []ports.Node
		wantErr   bool
		wantCount int
		wantLabel string
	}{
		{
			name:      "bare JSON array parses",
			text:      `[{"label":"Forward-Only Ingest","domain":"storage","sources":["n1","n2"]}]`,
			nodes:     []ports.Node{summaryNode("n1"), summaryNode("n2")},
			wantCount: 1,
			wantLabel: "Forward-Only Ingest",
		},
		{
			name:      "fenced JSON array is unwrapped",
			text:      "Here are the concepts:\n```json\n[{\"label\":\"Scope Gate\",\"sources\":[\"n3\"]}]\n```",
			nodes:     []ports.Node{summaryNode("n3")},
			wantCount: 1,
			wantLabel: "Scope Gate",
		},
		{
			name:    "no nodes returns empty without calling model",
			nodes:   nil,
			wantErr: false,
		},
		{
			name:    "generate error fails loud",
			err:     errors.New("boom"),
			nodes:   []ports.Node{summaryNode("n1")},
			wantErr: true,
		},
		{
			name:    "empty response fails loud",
			text:    "   ",
			nodes:   []ports.Node{summaryNode("n1")},
			wantErr: true,
		},
		{
			name:    "non-JSON response fails loud",
			text:    "sorry, I cannot do that",
			nodes:   []ports.Node{summaryNode("n1")},
			wantErr: true,
		},
		{
			name:    "malformed JSON array fails loud",
			text:    `[{"label": }]`,
			nodes:   []ports.Node{summaryNode("n1")},
			wantErr: true,
		},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			model := &conceptFakeModel{text: tc.text, err: tc.err}
			x, err := newSamplingConceptExtractor(model)
			if err != nil {
				t.Fatalf("newSamplingConceptExtractor: %v", err)
			}
			got, err := x.ExtractConcepts(context.Background(), tc.nodes)
			if tc.wantErr {
				if err == nil {
					t.Fatal("want error, got nil")
				}
				return
			}
			if err != nil {
				t.Fatalf("ExtractConcepts: %v", err)
			}
			if len(got) != tc.wantCount {
				t.Fatalf("count: want %d, got %d", tc.wantCount, len(got))
			}
			if tc.wantCount > 0 && got[0].Label != tc.wantLabel {
				t.Errorf("label: want %q, got %q", tc.wantLabel, got[0].Label)
			}
		})
	}
}

// TestSamplingConceptExtractor_PromptIncludesSummaries verifies the prompt the
// model receives carries each enriched node's id + summary so the model has the
// material to group across files.
func TestSamplingConceptExtractor_PromptIncludesSummaries(t *testing.T) {
	t.Parallel()
	model := &conceptFakeModel{text: `[]`}
	x, _ := newSamplingConceptExtractor(model)
	if _, err := x.ExtractConcepts(context.Background(), []ports.Node{summaryNode("alpha")}); err != nil {
		t.Fatalf("ExtractConcepts: %v", err)
	}
	prompt := model.gotPrompt
	if !strings.Contains(prompt, "alpha") || !strings.Contains(prompt, "summary of alpha") {
		t.Errorf("prompt missing node id/summary: %q", prompt)
	}
}

// TestMemSlugRegistry_FirstWriterWinsAndStable verifies first-writer-wins +
// deterministic slugify + cross-resolve stability of the in-memory registry.
// Uses concept.NewMemSlugRegistry (the promoted production type) to confirm
// the mcp ingest path gets the correct behaviour after the promotion.
func TestMemSlugRegistry_FirstWriterWinsAndStable(t *testing.T) {
	t.Parallel()
	reg := concept.NewMemSlugRegistry()

	// First encounter: candidate slugified and recorded.
	if got := reg.Resolve("forward-only-ingest", "Forward-Only Ingest"); got != "forward-only-ingest" {
		t.Errorf("first resolve: want forward-only-ingest, got %q", got)
	}
	// Repeat key: first-writer-wins, candidate ignored.
	if got := reg.Resolve("forward-only-ingest", "A Totally Different Label"); got != "forward-only-ingest" {
		t.Errorf("repeat resolve: want forward-only-ingest (first wins), got %q", got)
	}
	// Distinct key: new slug minted deterministically.
	if got := reg.Resolve("scope-gate", "Scope Gate!"); got != "scope-gate" {
		t.Errorf("distinct resolve: want scope-gate, got %q", got)
	}
}

func TestSlugifyConcept_Deterministic(t *testing.T) {
	t.Parallel()
	tests := []struct{ in, want string }{
		{"Forward-Only Ingest", "forward-only-ingest"},
		{"  Trim  Me  ", "trim-me"},
		{"CONCEPT__group!!extract", "concept-group-extract"},
		{"already-slugged", "already-slugged"},
		{"!!!", ""},
		{"", ""},
	}
	for _, tc := range tests {
		if got := slugifyConcept(tc.in); got != tc.want {
			t.Errorf("slugifyConcept(%q) = %q, want %q", tc.in, got, tc.want)
		}
	}
}
