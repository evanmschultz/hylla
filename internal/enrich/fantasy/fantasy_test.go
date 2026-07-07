// Package fantasy tests verify the API-key-direct enrichment adapter builds a
// prompt from a NodeContext and maps the model response to an EnrichResult.
package fantasy

import (
	"context"
	"errors"
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/ports"
)

// fakeModel is a ports.ChatModel double that captures the prompt it receives
// and returns a canned text/error, so Enrich can be exercised without a live
// provider.
type fakeModel struct {
	gotPrompt string
	text      string
	err       error
}

func (m *fakeModel) Generate(_ context.Context, prompt string) (string, error) {
	m.gotPrompt = prompt
	return m.text, m.err
}

func nodeWith(id, kind string) ports.Node {
	var n ports.Node
	n.Core.ID = id
	n.Core.Kind = kind
	return n
}

// TestNewAdapter_NilModel verifies a nil model is rejected.
func TestNewAdapter_NilModel(t *testing.T) {
	t.Parallel()
	if _, err := NewAdapter(nil, "m"); err == nil {
		t.Fatalf("expected error for nil model")
	}
}

// TestAvailable verifies the capability probe passes when a model is wired and
// fails loud when not.
func TestAvailable(t *testing.T) {
	t.Parallel()
	a, err := NewAdapter(&fakeModel{}, "m")
	if err != nil {
		t.Fatalf("new adapter: %v", err)
	}
	if err := a.Available(context.Background()); err != nil {
		t.Fatalf("expected available, got %v", err)
	}
	var nilAdapter *Adapter
	if err := nilAdapter.Available(context.Background()); err == nil {
		t.Fatalf("expected error for nil adapter")
	}
}

// TestEnrich_BuildsPromptAndMaps verifies the prompt includes the node, SCC
// members, and dep summaries, and that the response maps to an EnrichResult
// with provenance carrying the model id.
func TestEnrich_BuildsPromptAndMaps(t *testing.T) {
	t.Parallel()
	model := &fakeModel{text: "  bottom-up summary  "}
	a, err := NewAdapter(model, "gpt-x")
	if err != nil {
		t.Fatalf("new adapter: %v", err)
	}
	nc := ports.NodeContext{
		Node:         nodeWith("pkg/a.Foo", "code.Block"),
		DepSummaries: []string{"dep one summary", "  ", "dep two summary"},
		SCCMembers: []ports.Node{
			nodeWith("pkg/a.Foo", "code.Block"),
			nodeWith("pkg/a.Bar", "code.Block"),
		},
	}
	result, err := a.Enrich(context.Background(), nc)
	if err != nil {
		t.Fatalf("enrich: %v", err)
	}
	if result.Summary != "bottom-up summary" {
		t.Fatalf("expected trimmed summary, got %q", result.Summary)
	}
	if result.Provenance != "enrich-fantasy-direct@gpt-x" {
		t.Fatalf("expected provenance with model, got %q", result.Provenance)
	}

	prompt := model.gotPrompt
	for _, want := range []string{"pkg/a.Foo", "pkg/a.Bar", "dependency cycle", "dep one summary", "dep two summary"} {
		if !strings.Contains(prompt, want) {
			t.Fatalf("prompt missing %q; prompt=%q", want, prompt)
		}
	}
	// A blank dep summary is NO LONGER silently dropped: it is surfaced as a
	// "(no summary available)" entry so the model sees the gap (the §6.3 gate
	// guarantees containment children are non-empty, so any blank here is a
	// genuine non-containment signal worth showing).
	if !strings.Contains(prompt, "(no summary available)") {
		t.Fatalf("blank dep summary should be surfaced, not dropped; prompt=%q", prompt)
	}
}

// TestBuildPrompt_GroundingDirectiveAndAllSummaries pins the two §6.3 grounding
// behaviors of buildPrompt directly (it is a pure function — no LLM needed):
//  1. EVERY dep summary is listed, including an empty one rendered as a "(no
//     summary available)" entry rather than silently dropped; and
//  2. the prompt carries an explicit grounding DIRECTIVE instructing the model
//     that the summary must account for every listed dependency.
func TestBuildPrompt_GroundingDirectiveAndAllSummaries(t *testing.T) {
	t.Parallel()

	nc := ports.NodeContext{
		Node:         nodeWith("pkg/foo.go", "code.file"),
		DepSummaries: []string{"child one summary", "", "child three summary"},
	}
	prompt := buildPrompt(nc)

	// All three dep entries present: the two real summaries AND the placeholder
	// for the empty one (so it is not dropped).
	for _, want := range []string{"child one summary", "child three summary", "(no summary available)"} {
		if !strings.Contains(prompt, want) {
			t.Errorf("prompt missing %q; prompt=%q", want, prompt)
		}
	}

	// Explicit grounding directive: must instruct grounding in EVERY dependency.
	if !strings.Contains(prompt, "MUST be grounded in EVERY dependency") {
		t.Errorf("prompt missing the grounding directive; prompt=%q", prompt)
	}

	// The three dep bullets must all be present (two real + one placeholder).
	if got := strings.Count(prompt, "- "); got < 3 {
		t.Errorf("expected at least 3 dep bullets, got %d; prompt=%q", got, prompt)
	}
}

// TestBuildPrompt_NoDepsOmitsDirective verifies the grounding directive only
// appears when there ARE dependency summaries — a leaf node with no deps gets a
// clean prompt with no dangling grounding clause.
func TestBuildPrompt_NoDepsOmitsDirective(t *testing.T) {
	t.Parallel()

	prompt := buildPrompt(ports.NodeContext{Node: nodeWith("leaf", "code.function")})
	if strings.Contains(prompt, "Grounding requirement") {
		t.Errorf("leaf node prompt should omit the grounding directive; prompt=%q", prompt)
	}
	if strings.Contains(prompt, "Dependency summaries") {
		t.Errorf("leaf node prompt should omit the dep section; prompt=%q", prompt)
	}
}

// TestEnrich_GenerateErrorWraps verifies model errors bubble up wrapped.
func TestEnrich_GenerateErrorWraps(t *testing.T) {
	t.Parallel()
	sentinel := errors.New("provider down")
	a, _ := NewAdapter(&fakeModel{err: sentinel}, "m")
	_, err := a.Enrich(context.Background(), ports.NodeContext{Node: nodeWith("n", "code.Block")})
	if !errors.Is(err, sentinel) {
		t.Fatalf("expected wrapped sentinel, got %v", err)
	}
}

// TestEnrich_EmptySummaryFailsLoud verifies empty model output errors rather
// than producing a silent empty summary.
func TestEnrich_EmptySummaryFailsLoud(t *testing.T) {
	t.Parallel()
	a, _ := NewAdapter(&fakeModel{text: "   "}, "m")
	if _, err := a.Enrich(context.Background(), ports.NodeContext{Node: nodeWith("n", "code.Block")}); err == nil {
		t.Fatalf("expected fail-loud on empty summary")
	}
}

// TestNodeLabel_Fallbacks verifies label rendering across id/kind presence.
func TestNodeLabel_Fallbacks(t *testing.T) {
	t.Parallel()
	cases := []struct {
		node ports.Node
		want string
	}{
		{nodeWith("id1", "code.Block"), "id1 (code.Block)"},
		{nodeWith("id1", ""), "id1"},
		{nodeWith("", "code.Block"), "code.Block"},
		{nodeWith("", ""), "<unidentified node>"},
	}
	for _, tc := range cases {
		if got := nodeLabel(tc.node); got != tc.want {
			t.Fatalf("nodeLabel: expected %q, got %q", tc.want, got)
		}
	}
}

// TestEnrich_SingleNodeNoCycleSection verifies an acyclic single-node unit omits
// the cycle section and dep section.
func TestEnrich_SingleNodeNoCycleSection(t *testing.T) {
	t.Parallel()
	model := &fakeModel{text: "summary"}
	a, _ := NewAdapter(model, "m")
	if _, err := a.Enrich(context.Background(), ports.NodeContext{Node: nodeWith("solo", "code.Block")}); err != nil {
		t.Fatalf("enrich: %v", err)
	}
	prompt := model.gotPrompt
	if strings.Contains(prompt, "dependency cycle") {
		t.Fatalf("did not expect cycle section; prompt=%q", prompt)
	}
	if strings.Contains(prompt, "Dependency summaries") {
		t.Fatalf("did not expect dep section; prompt=%q", prompt)
	}
}

// staticAssertPort confirms *Adapter satisfies ports.EnrichmentPort at compile
// time.
var _ ports.EnrichmentPort = (*Adapter)(nil)
