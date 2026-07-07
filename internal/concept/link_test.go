package concept_test

import (
	"context"
	"errors"
	"testing"

	"github.com/evanmschultz/hylla/internal/concept"
	"github.com/evanmschultz/hylla/internal/ports"
)

// verdict is one pre-set analogy ruling keyed by the unordered slug pair. It is
// the data a dataJudge yields verbatim from the test's table — NOT a behavioral
// mock: the judge performs no logic, it just returns the analogy data the test
// declared, the same way a fixture file would.
type verdict struct {
	analogous  bool
	confidence float64
}

// dataJudge is a REAL-DATA provider for concept.AnalogyJudge: it looks up the
// pre-set verdict for an (a,b) slug pair (order-independent) from the test's data
// table and returns it. It carries one optional canned error to drive the
// fail-loud path. It encodes no analogy reasoning of its own — every verdict is
// data the test supplied, so it is a data provider, not a behavioral mock.
type dataJudge struct {
	verdicts map[[2]string]verdict
	err      error
	calls    int
}

func key(a, b string) [2]string {
	if a <= b {
		return [2]string{a, b}
	}
	return [2]string{b, a}
}

func (j *dataJudge) Judge(_ context.Context, a, b concept.ConceptInfo) (bool, float64, error) {
	j.calls++
	if j.err != nil {
		return false, 0, j.err
	}
	v := j.verdicts[key(a.Slug, b.Slug)]
	return v.analogous, v.confidence, nil
}

// findEdge returns the analogous-to edge for the unordered slug pair, or false.
func findEdge(edges []ports.Edge, a, b string) (ports.Edge, bool) {
	for _, e := range edges {
		if (e.SourceNodeID == a && e.TargetNodeID == b) ||
			(e.SourceNodeID == b && e.TargetNodeID == a) {
			return e, true
		}
	}
	return ports.Edge{}, false
}

// bio/knot are the canonical cross-domain killer-feature pair: a biology
// "entanglement" and a knot-theory "linking number" that name the SAME deep idea.
var (
	bio     = concept.ConceptInfo{Slug: "entanglement", Label: "Entanglement", Domain: "biology"}
	knot    = concept.ConceptInfo{Slug: "linking-number", Label: "Linking Number", Domain: "math/knot-theory"}
	bioTwin = concept.ConceptInfo{Slug: "gene-expression", Label: "Gene Expression", Domain: "biology"}
)

// TestLinkCorpus drives the full candidate-generation → judge → mint flow over
// real ConceptInfo data with a data-provider judge. Each case asserts a distinct
// invariant of the killer feature.
func TestLinkCorpus(t *testing.T) {
	t.Parallel()

	tests := []struct {
		name     string
		concepts []concept.ConceptInfo
		verdicts map[[2]string]verdict
		// wantEdges is the set of unordered slug pairs expected to mint an edge.
		wantEdges [][2]string
		// wantCandidates is the number of cross-domain pairs handed to the judge.
		wantCandidates int
		// wantConfidence, when non-zero, asserts the minted edge's AlgoConfidence
		// for the first wantEdges pair.
		wantConfidence float64
	}{
		{
			name:     "positive cross-domain pair mints one analogous-to edge",
			concepts: []concept.ConceptInfo{bio, knot},
			verdicts: map[[2]string]verdict{
				key("entanglement", "linking-number"): {analogous: true, confidence: 0.92},
			},
			wantEdges:      [][2]string{{"entanglement", "linking-number"}},
			wantCandidates: 1,
			wantConfidence: 0.92,
		},
		{
			name:     "negative verdict mints no edge",
			concepts: []concept.ConceptInfo{bio, knot},
			verdicts: map[[2]string]verdict{
				key("entanglement", "linking-number"): {analogous: false, confidence: 0.1},
			},
			wantEdges:      nil,
			wantCandidates: 1,
		},
		{
			name:           "same-domain pair is skipped (never judged, never minted)",
			concepts:       []concept.ConceptInfo{bio, bioTwin},
			verdicts:       map[[2]string]verdict{},
			wantEdges:      nil,
			wantCandidates: 0,
		},
		{
			name:     "positive verdict with zero confidence uses the fallback",
			concepts: []concept.ConceptInfo{bio, knot},
			verdicts: map[[2]string]verdict{
				key("entanglement", "linking-number"): {analogous: true, confidence: 0},
			},
			wantEdges:      [][2]string{{"entanglement", "linking-number"}},
			wantCandidates: 1,
			wantConfidence: 0.5,
		},
	}

	for _, tt := range tests {
		tt := tt
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			judge := &dataJudge{verdicts: tt.verdicts}
			res, err := concept.LinkCorpus(context.Background(), tt.concepts, judge)
			if err != nil {
				t.Fatalf("LinkCorpus = %v, want nil", err)
			}
			if res.CandidatePairs != tt.wantCandidates {
				t.Errorf("CandidatePairs = %d, want %d", res.CandidatePairs, tt.wantCandidates)
			}
			if len(res.Edges) != len(tt.wantEdges) {
				t.Fatalf("minted %d edges, want %d: %+v", len(res.Edges), len(tt.wantEdges), res.Edges)
			}
			for _, pair := range tt.wantEdges {
				e, ok := findEdge(res.Edges, pair[0], pair[1])
				if !ok {
					t.Fatalf("missing analogous-to edge for %v; got %+v", pair, res.Edges)
				}
				if e.RelationKind != concept.RelationKindAnalogousTo {
					t.Errorf("RelationKind = %q, want %q", e.RelationKind, concept.RelationKindAnalogousTo)
				}
				if e.AlgoProvenance != concept.AnalogyAlgoProvenance {
					t.Errorf("AlgoProvenance = %q, want %q", e.AlgoProvenance, concept.AnalogyAlgoProvenance)
				}
				if e.ConfidenceTier != ports.INFERRED {
					t.Errorf("ConfidenceTier = %q, want INFERRED", e.ConfidenceTier)
				}
				if e.ArtifactRef != concept.CorpusRef {
					t.Errorf("ArtifactRef = %v, want CorpusRef %v", e.ArtifactRef, concept.CorpusRef)
				}
				if e.Version != concept.CorpusVersion {
					t.Errorf("Version = %v, want CorpusVersion %v", e.Version, concept.CorpusVersion)
				}
				if vErr := e.Validate(); vErr != nil {
					t.Errorf("minted edge fails ports.Edge.Validate: %v", vErr)
				}
			}
			if tt.wantConfidence != 0 && len(res.Edges) > 0 {
				if got := res.Edges[0].AlgoConfidence; got != tt.wantConfidence {
					t.Errorf("AlgoConfidence = %v, want %v", got, tt.wantConfidence)
				}
			}
		})
	}
}

// TestLinkCorpus_JudgeError_FailsLoud verifies a judge error aborts the whole run
// loudly rather than returning a partial edge set masked as success (§1.1.20).
func TestLinkCorpus_JudgeError_FailsLoud(t *testing.T) {
	t.Parallel()
	judge := &dataJudge{err: errors.New("model down")}
	_, err := concept.LinkCorpus(context.Background(), []concept.ConceptInfo{bio, knot}, judge)
	if err == nil {
		t.Fatal("want fail-loud error on judge failure, got nil")
	}
}

// TestLinkCorpus_NilJudge_FailsLoud verifies construction-time fail-loud on a nil
// seam: a linker with no judge could only ever return an empty edge set.
func TestLinkCorpus_NilJudge_FailsLoud(t *testing.T) {
	t.Parallel()
	if _, err := concept.LinkCorpus(context.Background(), []concept.ConceptInfo{bio, knot}, nil); err == nil {
		t.Fatal("want fail-loud error on nil judge, got nil")
	}
}

// TestLinkCorpus_EmptySlug_FailsLoud verifies an empty concept slug aborts loudly
// — an analogy edge needs two addressable endpoints.
func TestLinkCorpus_EmptySlug_FailsLoud(t *testing.T) {
	t.Parallel()
	bad := concept.ConceptInfo{Slug: "", Label: "x", Domain: "biology"}
	judge := &dataJudge{verdicts: map[[2]string]verdict{}}
	if _, err := concept.LinkCorpus(context.Background(), []concept.ConceptInfo{bad, knot}, judge); err == nil {
		t.Fatal("want fail-loud error on empty slug, got nil")
	}
}

// TestLinkCorpus_NeverJudgesIdenticalSlug verifies a same-slug pair across
// domains is skipped (the exact-match collapse already merges identical slugs, so
// re-judging is redundant) — no candidate, no judge call, no self-edge.
func TestLinkCorpus_NeverJudgesIdenticalSlug(t *testing.T) {
	t.Parallel()
	// Same slug, different domains — must be skipped before judging.
	a := concept.ConceptInfo{Slug: "duality", Label: "Duality", Domain: "math"}
	b := concept.ConceptInfo{Slug: "duality", Label: "Duality", Domain: "physics"}
	judge := &dataJudge{verdicts: map[[2]string]verdict{}}
	res, err := concept.LinkCorpus(context.Background(), []concept.ConceptInfo{a, b}, judge)
	if err != nil {
		t.Fatalf("LinkCorpus = %v, want nil", err)
	}
	if res.CandidatePairs != 0 {
		t.Errorf("CandidatePairs = %d, want 0 (identical slug must be skipped)", res.CandidatePairs)
	}
	if judge.calls != 0 {
		t.Errorf("judge called %d times, want 0", judge.calls)
	}
	if len(res.Edges) != 0 {
		t.Errorf("minted %d edges, want 0 (no self-analogy)", len(res.Edges))
	}
}
