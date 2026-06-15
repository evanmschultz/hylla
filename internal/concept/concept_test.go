package concept_test

import (
	"context"
	"errors"
	"testing"

	"github.com/evanmschultz/hylla/internal/concept"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// fakeExtractor is a canned ConceptExtractor seam: it returns the configured
// concepts (or error) regardless of input, and records the last call's nodes.
type fakeExtractor struct {
	concepts []concept.ExtractedConcept
	err      error
	gotNodes []ports.Node
}

func (f *fakeExtractor) ExtractConcepts(_ context.Context, nodes []ports.Node) ([]concept.ExtractedConcept, error) {
	f.gotNodes = nodes
	if f.err != nil {
		return nil, f.err
	}
	return f.concepts, nil
}

// memRegistry is a stable-on-first-encounter in-memory SlugRegistry: the first
// candidate seen for a key wins and is reused on every later Resolve.
type memRegistry struct {
	seen map[string]string
}

func newMemRegistry() *memRegistry { return &memRegistry{seen: map[string]string{}} }

func (m *memRegistry) Resolve(key, candidate string) string {
	if got, ok := m.seen[key]; ok {
		return got
	}
	m.seen[key] = candidate
	return candidate
}

// emptyRegistry always returns "" to exercise the fail-loud empty-slug path.
type emptyRegistry struct{}

func (emptyRegistry) Resolve(_, _ string) string { return "" }

func enriched(ids ...string) []ports.Node {
	out := make([]ports.Node, 0, len(ids))
	for _, id := range ids {
		out = append(out, ports.Node{Core: ports.NodeCore{
			ID:      id,
			Kind:    "code.Block",
			Summary: "summary of " + id,
		}, CodeExt: &ports.CodeNodeExt{}})
	}
	return out
}

var testRef = core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"}

func TestNewEngine_NilSeams_Errors(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name      string
		extractor concept.ConceptExtractor
		registry  concept.SlugRegistry
	}{
		{"nil extractor", nil, newMemRegistry()},
		{"nil registry", &fakeExtractor{}, nil},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			if _, err := concept.NewEngine(tc.extractor, tc.registry); err == nil {
				t.Fatalf("NewEngine(%s): want error, got nil", tc.name)
			}
		})
	}
}

func TestEngine_Extract_DeterministicSlugsAndEdges(t *testing.T) {
	t.Parallel()
	fx := &fakeExtractor{concepts: []concept.ExtractedConcept{
		{Label: "Forward-Only Ingest!", Domain: "storage/ingest", SourceNodeIDs: []string{"n1", "n2"}},
		{Label: "Scope Gate", Domain: "", SourceNodeIDs: []string{"n3"}},
	}}
	eng, err := concept.NewEngine(fx, newMemRegistry())
	if err != nil {
		t.Fatalf("NewEngine: %v", err)
	}

	res, err := eng.Extract(context.Background(), testRef, enriched("n1", "n2", "n3"))
	if err != nil {
		t.Fatalf("Extract: %v", err)
	}

	if len(res.Nodes) != 2 {
		t.Fatalf("Nodes: want 2, got %d", len(res.Nodes))
	}
	// §6.9: lowercase, non-alphanumeric runs -> single hyphen, trimmed.
	if got := res.Nodes[0].ConceptExt.Slug; got != "forward-only-ingest" {
		t.Errorf("slug[0]: want forward-only-ingest, got %q", got)
	}
	if got := res.Nodes[0].Core.ID; got != "forward-only-ingest" {
		t.Errorf("node ID[0]: want forward-only-ingest, got %q", got)
	}
	if got := res.Nodes[0].Core.Kind; got != "concept.Concept" {
		t.Errorf("kind[0]: want concept.Concept, got %q", got)
	}
	if got := res.Nodes[0].ConceptExt.Domain; got != "storage/ingest" {
		t.Errorf("domain[0]: want storage/ingest, got %q", got)
	}
	if got := res.Nodes[0].Core.EnrichmentAlgoProvenance; got != concept.AlgoProvenance {
		t.Errorf("provenance[0]: want %q, got %q", concept.AlgoProvenance, got)
	}
	if got := res.Nodes[1].ConceptExt.Slug; got != "scope-gate" {
		t.Errorf("slug[1]: want scope-gate, got %q", got)
	}

	// Each concept node must validate against the port Kind<->Ext invariant AND
	// live in the reserved CORPUS scope (Q2, §4.10) — NOT the per-artifact ref —
	// so cross-artifact slug identity can collapse to one physical row. The
	// version must be the fixed CorpusVersion so a repeat write is an idempotent
	// upsert rather than a forward-only rewind.
	for i := range res.Nodes {
		if err := res.Nodes[i].Core.Validate(&res.Nodes[i]); err != nil {
			t.Errorf("node[%d].Validate: %v", i, err)
		}
		if got := res.Nodes[i].Core.ArtifactRef; got != concept.CorpusRef {
			t.Errorf("node[%d] ArtifactRef: want CorpusRef %v, got %v", i, concept.CorpusRef, got)
		}
		if got := res.Nodes[i].Core.Version; got != concept.CorpusVersion {
			t.Errorf("node[%d] Version: want CorpusVersion %v, got %v", i, concept.CorpusVersion, got)
		}
	}

	// Edges: 2 for concept 0 + 1 for concept 1 = 3, all INFERRED, concept->source.
	if len(res.Edges) != 3 {
		t.Fatalf("Edges: want 3, got %d", len(res.Edges))
	}
	for i, ed := range res.Edges {
		if ed.ConfidenceTier != ports.INFERRED {
			t.Errorf("edge[%d] tier: want INFERRED, got %q", i, ed.ConfidenceTier)
		}
		if ed.RelationKind != concept.RelationKindExpresses {
			t.Errorf("edge[%d] kind: want %q, got %q", i, concept.RelationKindExpresses, ed.RelationKind)
		}
		if ed.AlgoProvenance != concept.AlgoProvenance {
			t.Errorf("edge[%d] provenance: want %q, got %q", i, concept.AlgoProvenance, ed.AlgoProvenance)
		}
		// Edges stay in the PER-ARTIFACT scope (NOT CorpusRef): the expresses
		// edge belongs to the artifact that expressed the concept, so a scoped
		// QueryEdges(artifact) returns it (Q2, §4.10).
		if ed.ArtifactRef != testRef {
			t.Errorf("edge[%d] ArtifactRef: want per-artifact %v, got %v", i, testRef, ed.ArtifactRef)
		}
		if err := ed.Validate(); err != nil {
			t.Errorf("edge[%d].Validate: %v", i, err)
		}
	}
	// First edge links concept slug -> source node n1.
	if res.Edges[0].SourceNodeID != "forward-only-ingest" || res.Edges[0].TargetNodeID != "n1" {
		t.Errorf("edge[0]: want forward-only-ingest->n1, got %s->%s",
			res.Edges[0].SourceNodeID, res.Edges[0].TargetNodeID)
	}
	if res.Edges[0].Provenance.SourceFile != "n1" {
		t.Errorf("edge[0] provenance.SourceFile: want n1, got %q", res.Edges[0].Provenance.SourceFile)
	}
}

func TestEngine_Extract_StableSlugAcrossReruns(t *testing.T) {
	t.Parallel()
	reg := newMemRegistry()
	fx := &fakeExtractor{concepts: []concept.ExtractedConcept{
		{Label: "Forward Only Ingest", SourceNodeIDs: []string{"n1"}},
	}}
	eng, err := concept.NewEngine(fx, reg)
	if err != nil {
		t.Fatalf("NewEngine: %v", err)
	}

	r1, err := eng.Extract(context.Background(), testRef, enriched("n1"))
	if err != nil {
		t.Fatalf("Extract run 1: %v", err)
	}
	// Second run: the LLM relabels the SAME concept; the registry must reuse the
	// first-encounter slug because the §6.9 key is identical.
	fx.concepts = []concept.ExtractedConcept{
		{Label: "forward only ingest", SourceNodeIDs: []string{"n1"}},
	}
	r2, err := eng.Extract(context.Background(), testRef, enriched("n1"))
	if err != nil {
		t.Fatalf("Extract run 2: %v", err)
	}

	if r1.Nodes[0].ConceptExt.Slug != r2.Nodes[0].ConceptExt.Slug {
		t.Errorf("slug not stable across reruns: %q vs %q",
			r1.Nodes[0].ConceptExt.Slug, r2.Nodes[0].ConceptExt.Slug)
	}
	if r2.Nodes[0].ConceptExt.Slug != "forward-only-ingest" {
		t.Errorf("rerun slug: want forward-only-ingest, got %q", r2.Nodes[0].ConceptExt.Slug)
	}
}

// TestEngine_Extract_IdenticalSlugMerges verifies the dedup invariant: two
// ExtractedConcepts whose distinct Labels slugify to the SAME canonical slug
// must produce exactly ONE concept node (no two ports.Node sharing a Core.ID)
// and a MERGED, deduped edge set spanning both concepts' SourceNodeIDs.
func TestEngine_Extract_IdenticalSlugMerges(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name      string
		concepts  []concept.ExtractedConcept
		wantNodes int
		wantEdges int
		wantSlug  string
	}{
		{
			name: "distinct labels same slug merge sources",
			concepts: []concept.ExtractedConcept{
				{Label: "Forward-Only Ingest", SourceNodeIDs: []string{"n1", "n2"}},
				{Label: "Forward Only Ingest!", SourceNodeIDs: []string{"n3"}},
			},
			wantNodes: 1,
			wantEdges: 3, // n1, n2 from first + n3 from second
			wantSlug:  "forward-only-ingest",
		},
		{
			name: "overlapping source ids deduped on merge",
			concepts: []concept.ExtractedConcept{
				{Label: "Scope Gate", SourceNodeIDs: []string{"n1", "n2"}},
				{Label: "scope-gate", SourceNodeIDs: []string{"n2", "n3"}},
			},
			wantNodes: 1,
			wantEdges: 3, // n1, n2 from first; n2 deduped, n3 added from second
			wantSlug:  "scope-gate",
		},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			eng, err := concept.NewEngine(&fakeExtractor{concepts: tc.concepts}, newMemRegistry())
			if err != nil {
				t.Fatalf("NewEngine: %v", err)
			}
			res, err := eng.Extract(context.Background(), testRef, enriched("n1", "n2", "n3"))
			if err != nil {
				t.Fatalf("Extract: %v", err)
			}
			if len(res.Nodes) != tc.wantNodes {
				t.Fatalf("Nodes: want %d, got %d", tc.wantNodes, len(res.Nodes))
			}
			if res.Nodes[0].ConceptExt.Slug != tc.wantSlug {
				t.Errorf("slug: want %q, got %q", tc.wantSlug, res.Nodes[0].ConceptExt.Slug)
			}
			if len(res.Edges) != tc.wantEdges {
				t.Fatalf("Edges: want %d, got %d (edges=%v)", tc.wantEdges, len(res.Edges), res.Edges)
			}
			// No two edges may share the same (source,target) pair.
			seen := map[[2]string]bool{}
			for _, ed := range res.Edges {
				k := [2]string{ed.SourceNodeID, ed.TargetNodeID}
				if seen[k] {
					t.Errorf("duplicate edge %v->%v after merge", ed.SourceNodeID, ed.TargetNodeID)
				}
				seen[k] = true
			}
		})
	}
}

func TestEngine_Extract_FailLoud(t *testing.T) {
	t.Parallel()

	t.Run("empty slug from label", func(t *testing.T) {
		t.Parallel()
		fx := &fakeExtractor{concepts: []concept.ExtractedConcept{{Label: "!!!", SourceNodeIDs: []string{"n1"}}}}
		eng, _ := concept.NewEngine(fx, newMemRegistry())
		if _, err := eng.Extract(context.Background(), testRef, enriched("n1")); err == nil {
			t.Fatal("want error on all-punctuation label, got nil")
		}
	})

	t.Run("empty slug from registry", func(t *testing.T) {
		t.Parallel()
		fx := &fakeExtractor{concepts: []concept.ExtractedConcept{{Label: "Valid Concept"}}}
		eng, _ := concept.NewEngine(fx, emptyRegistry{})
		if _, err := eng.Extract(context.Background(), testRef, enriched("n1")); err == nil {
			t.Fatal("want error on empty registry slug, got nil")
		}
	})

	t.Run("extractor error is wrapped", func(t *testing.T) {
		t.Parallel()
		sentinel := errors.New("boom")
		fx := &fakeExtractor{err: sentinel}
		eng, _ := concept.NewEngine(fx, newMemRegistry())
		_, err := eng.Extract(context.Background(), testRef, enriched("n1"))
		if !errors.Is(err, sentinel) {
			t.Fatalf("want wrapped sentinel, got %v", err)
		}
	})
}
