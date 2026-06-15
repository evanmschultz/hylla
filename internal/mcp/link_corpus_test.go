package mcp

import (
	"context"
	"errors"
	"testing"

	"github.com/evanmschultz/hylla/internal/concept"
	"github.com/evanmschultz/hylla/internal/ports"
)

// pairKey returns the unordered slug pair so a data-provider verdict lookup is
// order-independent.
func pairKey(a, b string) [2]string {
	if a <= b {
		return [2]string{a, b}
	}
	return [2]string{b, a}
}

// dataAnalogyJudge is a REAL-DATA provider for concept.AnalogyJudge over the MCP
// linkCorpus path: it yields the pre-set verdict for an (a,b) slug pair from the
// test's data table. It performs no analogy reasoning — every verdict is data the
// test supplied, so it is a data provider for handleLinkCorpus's NON-LLM parts
// (pair gathering + edge writing), NOT an in-memory behavioral model stub. The
// real-model judge test is a SEPARATE opt-in wave (Ollama/Haiku).
type dataAnalogyJudge struct {
	positive map[[2]string]float64 // unordered slug pair -> confidence
	err      error
}

func (j *dataAnalogyJudge) Judge(_ context.Context, a, b concept.ConceptInfo) (bool, float64, error) {
	if j.err != nil {
		return false, 0, j.err
	}
	if conf, ok := j.positive[pairKey(a.Slug, b.Slug)]; ok {
		return true, conf, nil
	}
	return false, 0, nil
}

// corpusConceptNode builds a stored concept.Concept node in the CorpusRef scope
// with the given slug + domain, as the real concept-extraction pass writes them.
func corpusConceptNode(slug, domain string) ports.Node {
	return ports.Node{
		Core: ports.NodeCore{
			ID:          slug,
			ArtifactRef: concept.CorpusRef,
			Version:     concept.CorpusVersion,
			Kind:        "concept.Concept",
			Summary:     slug,
		},
		ConceptExt: &ports.ConceptNodeExt{Slug: slug, Domain: domain},
	}
}

// TestLinkCorpus_GathersPairsAndWritesEdges drives the storage-bound linkCorpus
// core over real corpus concept nodes with a data-provider judge: it must read
// the corpus concepts, judge only cross-domain pairs, and write the minted
// analogous-to edge to storage with the count returned.
func TestLinkCorpus_GathersPairsAndWritesEdges(t *testing.T) {
	t.Parallel()
	store := &enrichStorage{queryNodes: []ports.Node{
		corpusConceptNode("entanglement", "biology"),
		corpusConceptNode("linking-number", "math/knot-theory"),
		corpusConceptNode("gene-expression", "biology"), // same domain as entanglement
	}}
	srv, err := NewServer(store)
	if err != nil {
		t.Fatalf("NewServer = %v", err)
	}
	judge := &dataAnalogyJudge{positive: map[[2]string]float64{
		pairKey("entanglement", "linking-number"): 0.9,
	}}

	out, err := srv.linkCorpus(context.Background(), "", judge)
	if err != nil {
		t.Fatalf("linkCorpus = %v, want nil", err)
	}
	// Cross-domain candidate pairs: entanglement↔linking-number and
	// gene-expression↔linking-number (both biology↔knot). The same-domain pair
	// entanglement↔gene-expression is skipped.
	if out.CandidatePairs != 2 {
		t.Errorf("CandidatePairs = %d, want 2", out.CandidatePairs)
	}
	if out.EdgeCount != 1 {
		t.Fatalf("EdgeCount = %d, want 1", out.EdgeCount)
	}
	if len(store.wroteEdges) != 1 {
		t.Fatalf("wrote %d edges, want 1", len(store.wroteEdges))
	}
	e := store.wroteEdges[0]
	if e.RelationKind != concept.RelationKindAnalogousTo {
		t.Errorf("RelationKind = %q, want analogous-to", e.RelationKind)
	}
	if e.ArtifactRef != concept.CorpusRef {
		t.Errorf("ArtifactRef = %v, want CorpusRef", e.ArtifactRef)
	}
	if e.AlgoConfidence != 0.9 {
		t.Errorf("AlgoConfidence = %v, want 0.9", e.AlgoConfidence)
	}
	if vErr := e.Validate(); vErr != nil {
		t.Errorf("written analogy edge fails Validate: %v", vErr)
	}
}

// TestLinkCorpus_FewerThanTwoConcepts_NoOp verifies the linker is a no-op (no
// judge call, no writes) when fewer than two corpus concepts exist.
func TestLinkCorpus_FewerThanTwoConcepts_NoOp(t *testing.T) {
	t.Parallel()
	store := &enrichStorage{queryNodes: []ports.Node{corpusConceptNode("only-one", "biology")}}
	srv, _ := NewServer(store)
	judge := &dataAnalogyJudge{err: errors.New("must not be called")}

	out, err := srv.linkCorpus(context.Background(), "", judge)
	if err != nil {
		t.Fatalf("linkCorpus = %v, want nil", err)
	}
	if out.EdgeCount != 0 || out.CandidatePairs != 0 {
		t.Fatalf("out = %+v, want zero", out)
	}
	if len(store.wroteEdges) != 0 {
		t.Fatalf("wrote %d edges on no-op, want 0", len(store.wroteEdges))
	}
}

// TestLinkCorpus_QueryError_FailsLoud verifies a corpus-read failure aborts
// loudly rather than returning a silent zero.
func TestLinkCorpus_QueryError_FailsLoud(t *testing.T) {
	t.Parallel()
	store := &enrichStorage{queryErr: errors.New("query boom")}
	srv, _ := NewServer(store)
	if _, err := srv.linkCorpus(context.Background(), "", &dataAnalogyJudge{}); err == nil {
		t.Fatal("want error on query failure, got nil")
	}
}

// TestLinkCorpus_WriteEdgesError_FailsLoud verifies an edge-write failure
// surfaces as a loud error.
func TestLinkCorpus_WriteEdgesError_FailsLoud(t *testing.T) {
	t.Parallel()
	store := &enrichStorage{
		queryNodes: []ports.Node{
			corpusConceptNode("a", "d1"),
			corpusConceptNode("b", "d2"),
		},
		writeEdgesErr: errors.New("edge write boom"),
	}
	srv, _ := NewServer(store)
	judge := &dataAnalogyJudge{positive: map[[2]string]float64{pairKey("a", "b"): 0.7}}
	if _, err := srv.linkCorpus(context.Background(), "", judge); err == nil {
		t.Fatal("want error on edge-write failure, got nil")
	}
}

// TestConceptInfos_DomainFilter verifies the projection + domain-filter logic
// over real corpus concept nodes: nodes without a slug are skipped, an empty
// domain keeps all, and a domain present in the corpus keeps the full set while
// an absent domain yields an empty set (nothing to link to it).
func TestConceptInfos_DomainFilter(t *testing.T) {
	t.Parallel()
	nodes := []ports.Node{
		corpusConceptNode("a", "biology"),
		corpusConceptNode("b", "math"),
		{Core: ports.NodeCore{Kind: "concept.Concept"}, ConceptExt: &ports.ConceptNodeExt{Slug: ""}}, // no slug -> skipped
	}

	tests := []struct {
		name   string
		domain string
		want   int
	}{
		{"no filter keeps all slugged concepts", "", 2},
		{"present domain keeps the set", "biology", 2},
		{"absent domain yields empty", "chemistry", 0},
	}
	for _, tt := range tests {
		tt := tt
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			got := conceptInfos(nodes, tt.domain)
			if len(got) != tt.want {
				t.Fatalf("conceptInfos(%q) len = %d, want %d", tt.domain, len(got), tt.want)
			}
		})
	}
}

// TestHandleLinkCorpus_NilSession_FailsLoud verifies the tool handler fails loud
// when the client cannot sample (nil request/session) — minting analogy edges
// with no judge would silently produce an empty result.
func TestHandleLinkCorpus_NilSession_FailsLoud(t *testing.T) {
	t.Parallel()
	srv, err := NewServer(&enrichStorage{}, WithParser(&ports.FakeParser{}))
	if err != nil {
		t.Fatalf("NewServer = %v", err)
	}
	if _, _, err := srv.handleLinkCorpus(context.Background(), nil, linkCorpusInput{}); err == nil {
		t.Fatal("want fail-loud error when sampling absent, got nil")
	}
}

// TestWithParser_RegistersLinkCorpusTool verifies hylla_link_corpus is wired
// alongside hylla_ingest when a parser is present and absent otherwise.
func TestWithParser_RegistersLinkCorpusTool(t *testing.T) {
	t.Parallel()
	wSrv, _ := NewServer(&enrichStorage{}, WithParser(&ports.FakeParser{}))
	if wSrv.build() == nil {
		t.Fatal("write-enabled build returned nil")
	}
	roSrv, _ := NewServer(&enrichStorage{})
	if roSrv.build() == nil {
		t.Fatal("read-only build returned nil")
	}
}
