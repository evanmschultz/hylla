package enrich

import (
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/ports"
)

// childIDs renders the containment-child IDs of a set of ports.Node values, so
// the table feeds the gate REAL node-derived inputs (the same NodeCore.ID the
// production path keys on) rather than bare literals.
func childIDs(children ...ports.Node) []string {
	out := make([]string, len(children))
	for i, c := range children {
		out[i] = c.Core.ID
	}
	return out
}

// TestContainmentComplete drives the pure §6.3 grounding gate over REAL
// ports.Node-derived inputs: all children summarized → nil; one empty/missing
// child → fail-loud naming it; an ineligible child → nil; no children → nil.
func TestContainmentComplete(t *testing.T) {
	t.Parallel()

	parent := ports.Node{Core: ports.NodeCore{ID: "pkg/foo.go", Kind: "code.file"}}
	childA := ports.Node{Core: ports.NodeCore{ID: "pkg/foo.go#A", Kind: "code.function"}}
	childB := ports.Node{Core: ports.NodeCore{ID: "pkg/foo.go#B", Kind: "code.function"}}

	tests := []struct {
		name       string
		children   []string
		summaries  map[string]string
		ineligible map[string]struct{}
		wantErr    bool
		wantNamed  string // substring the error must contain (the offending child).
	}{
		{
			name:      "all children summarized -> nil",
			children:  childIDs(childA, childB),
			summaries: map[string]string{childA.Core.ID: "summary A", childB.Core.ID: "summary B"},
		},
		{
			name:      "one empty child -> fail loud naming it",
			children:  childIDs(childA, childB),
			summaries: map[string]string{childA.Core.ID: "summary A", childB.Core.ID: ""},
			wantErr:   true,
			wantNamed: childB.Core.ID,
		},
		{
			name:      "one missing child -> fail loud naming it",
			children:  childIDs(childA, childB),
			summaries: map[string]string{childA.Core.ID: "summary A"}, // B absent entirely
			wantErr:   true,
			wantNamed: childB.Core.ID,
		},
		{
			name:       "ineligible child counts as satisfied -> nil",
			children:   childIDs(childA, childB),
			summaries:  map[string]string{childA.Core.ID: "summary A"},
			ineligible: map[string]struct{}{childB.Core.ID: {}},
		},
		{
			name:       "ineligible takes precedence over empty summary -> nil",
			children:   childIDs(childA),
			summaries:  map[string]string{childA.Core.ID: ""},
			ineligible: map[string]struct{}{childA.Core.ID: {}},
		},
		{
			name:     "no children -> nil",
			children: nil,
		},
		{
			name:     "empty children slice -> nil",
			children: []string{},
		},
	}

	for _, tt := range tests {
		tt := tt
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			err := containmentComplete(parent.Core.ID, tt.children, tt.summaries, tt.ineligible)
			if tt.wantErr {
				if err == nil {
					t.Fatalf("containmentComplete = nil, want fail-loud error")
				}
				if !strings.Contains(err.Error(), tt.wantNamed) {
					t.Errorf("error %q does not name offending child %q", err.Error(), tt.wantNamed)
				}
				if !strings.Contains(err.Error(), parent.Core.ID) {
					t.Errorf("error %q does not name the parent %q", err.Error(), parent.Core.ID)
				}
				return
			}
			if err != nil {
				t.Fatalf("containmentComplete = %v, want nil", err)
			}
		})
	}
}

// TestContainmentComplete_FirstOffenderDeterministic verifies the gate names the
// LEXICOGRAPHICALLY-FIRST unsummarized child regardless of slice order, so the
// fail-loud message is stable across runs (map iteration order cannot leak in).
func TestContainmentComplete_FirstOffenderDeterministic(t *testing.T) {
	t.Parallel()

	// Two unsummarized children; "a-child" sorts before "z-child".
	children := []string{"z-child", "a-child"}
	err := containmentComplete("parent", children, map[string]string{}, nil)
	if err == nil {
		t.Fatal("containmentComplete = nil, want error for two unsummarized children")
	}
	if !strings.Contains(err.Error(), "a-child") {
		t.Errorf("error %q should name the lexicographically-first offender a-child", err.Error())
	}
	if strings.Contains(err.Error(), "z-child") {
		t.Errorf("error %q named z-child; want only the first offender a-child", err.Error())
	}
}
