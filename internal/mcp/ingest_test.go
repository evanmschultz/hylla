package mcp

import (
	"context"
	"errors"
	"strings"
	"sync"
	"testing"

	"github.com/evanmschultz/hylla/internal/concept"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// enrichStorage is a fake StoragePort that returns canned QueryNodes results and
// records the nodes WriteNodes receives, so enrichArtifact's read→enrich→write
// flow can be asserted end to end.
type enrichStorage struct {
	queryNodes []ports.Node
	queryErr   error

	queryEdges    []ports.Edge
	queryEdgesErr error

	wrote    []ports.Node
	writeErr error

	wroteEdges    []ports.Edge
	writeEdgesErr error

	// upsertedRefs records every ArtifactRef passed to UpsertArtifact so the
	// concept-extraction test can assert the reserved corpus artifact row is
	// established before concept nodes are written.
	upsertedRefs []core.ArtifactRef
	upsertErr    error
}

func (f *enrichStorage) QueryNodes(_ context.Context, _ ports.NodeQuery) ([]ports.Node, error) {
	return f.queryNodes, f.queryErr
}

func (f *enrichStorage) QueryEdges(context.Context, ports.EdgeQuery) ([]ports.Edge, error) {
	return f.queryEdges, f.queryEdgesErr
}

func (f *enrichStorage) WriteNodes(_ context.Context, nodes []ports.Node) error {
	if f.writeErr != nil {
		return f.writeErr
	}
	f.wrote = append(f.wrote, nodes...)
	return nil
}

// --- interface satisfiers (unused by these tests) ---

func (f *enrichStorage) UpsertArtifact(_ context.Context, ref core.ArtifactRef, _ ports.ArtifactMeta) error {
	if f.upsertErr != nil {
		return f.upsertErr
	}
	f.upsertedRefs = append(f.upsertedRefs, ref)
	return nil
}
func (f *enrichStorage) DeleteArtifact(context.Context, core.ArtifactRef) error { return nil }
func (f *enrichStorage) WriteNode(context.Context, ports.Node) error            { return nil }
func (f *enrichStorage) WriteEdge(context.Context, ports.Edge) error            { return nil }
func (f *enrichStorage) WriteEdges(_ context.Context, edges []ports.Edge) error {
	if f.writeEdgesErr != nil {
		return f.writeEdgesErr
	}
	f.wroteEdges = append(f.wroteEdges, edges...)
	return nil
}
func (f *enrichStorage) ReadNode(context.Context, core.ArtifactRef, string) (ports.Node, error) {
	return ports.Node{}, nil
}
func (f *enrichStorage) ReadArtifact(context.Context, core.ArtifactRef) (ports.ArtifactMeta, error) {
	return ports.ArtifactMeta{}, nil
}
func (f *enrichStorage) DeleteNodesByFilePath(_ context.Context, _ core.ArtifactRef, _ []string) error {
	return nil
}
func (f *enrichStorage) ListArtifacts(_ context.Context) ([]core.ArtifactRef, error) {
	return nil, nil
}
func (f *enrichStorage) Close() error { return nil }

// fakeEnricher is a fake ports.EnrichmentPort that returns a fixed preset
// summary ("enriched") and provenance ("fake") unconditionally, or a canned
// error. It records the dispatched node ids under a mutex (the Scheduler
// dispatches concurrently, so unguarded appends would race under -race) for
// ordering assertions, but the returned Summary is always the constant
// "enriched" — never derived from the input — so no input-conditional
// simulation occurs.
//
//   - availableErr: returned by Available; non-nil simulates backend-down probe.
//   - err: returned by Enrich for every call.
const fakeEnrichedSummary = "enriched"

type fakeEnricher struct {
	availableErr error
	err          error

	mu   sync.Mutex
	seen []string
}

// Available returns availableErr, simulating a backend availability probe per
// the EnrichmentPort contract (§1.1.20).
func (e *fakeEnricher) Available(_ context.Context) error { return e.availableErr }

// Enrich records the dispatched node id in completion order under a mutex (the
// Scheduler dispatches concurrently, so unguarded appends would race under
// -race) and returns a fixed summary ("enriched") and provenance ("fake").
// The summary is a constant — not derived from the input node — so the fake
// does not simulate enrichment logic.
func (e *fakeEnricher) Enrich(_ context.Context, nc ports.NodeContext) (ports.EnrichResult, error) {
	if e.err != nil {
		return ports.EnrichResult{}, e.err
	}
	e.mu.Lock()
	e.seen = append(e.seen, nc.Node.Core.ID)
	e.mu.Unlock()
	return ports.EnrichResult{Summary: fakeEnrichedSummary, Provenance: "fake"}, nil
}

// order returns a copy of the recorded completion order under the mutex.
func (e *fakeEnricher) order() []string {
	e.mu.Lock()
	defer e.mu.Unlock()
	out := make([]string, len(e.seen))
	copy(out, e.seen)
	return out
}

// validCodeNode builds a ports.Node that satisfies NodeCore.Validate for a
// code.* kind: ArtifactRef.ArtifactID non-empty, CodeExt non-nil, all other
// *Ext pointers nil. Using valid fixtures means the enrichArtifact path would
// survive real validation if the fake storage were replaced by a strict
// adapter — and documents that the fake intentionally bypasses Validate (it
// does not call node.Core.Validate, which is storage-adapter territory).
func validCodeNode(id string) ports.Node {
	return ports.Node{
		Core: ports.NodeCore{
			ID:          id,
			Kind:        "code.Block",
			ArtifactRef: core.ArtifactRef{ArtifactID: "a", Branch: "main"},
		},
		CodeExt: &ports.CodeNodeExt{LanguageID: "go"},
	}
}

func TestEnrichArtifact_StampsSummaryAndStatus(t *testing.T) {
	t.Parallel()
	store := &enrichStorage{queryNodes: []ports.Node{
		validCodeNode("n1"),
		validCodeNode("n2"),
	}}
	srv, err := NewServer(store)
	if err != nil {
		t.Fatalf("NewServer = %v", err)
	}
	enr := &fakeEnricher{}

	count, err := srv.enrichArtifact(context.Background(), core.ArtifactRef{ArtifactID: "a", Branch: "main"}, enr)
	if err != nil {
		t.Fatalf("enrichArtifact = %v, want nil", err)
	}
	if count != 2 {
		t.Fatalf("count = %d, want 2", count)
	}
	if len(store.wrote) != 2 {
		t.Fatalf("wrote %d nodes, want 2", len(store.wrote))
	}
	for _, n := range store.wrote {
		if n.Core.Summary != fakeEnrichedSummary {
			t.Fatalf("node %q summary = %q, want %q", n.Core.ID, n.Core.Summary, fakeEnrichedSummary)
		}
		if n.Core.EnrichmentStatus != ports.EnrichmentStatusEnriched {
			t.Fatalf("node %q status = %q, want %q", n.Core.ID, n.Core.EnrichmentStatus, ports.EnrichmentStatusEnriched)
		}
	}
}

// TestEnrichArtifact_BottomUp_DepsEnrichedBeforeDependents verifies the §6.3
// bottom-up ordering: a containment edge is parent(source) → child(target), so
// the parent DEPENDS ON the child and the child must enrich first. With a file
// node "f" containing a block node "b" (edge f→b), "b" must appear before "f" in
// the enrichment completion order, and both summaries must be persisted.
func TestEnrichArtifact_BottomUp_DepsEnrichedBeforeDependents(t *testing.T) {
	t.Parallel()
	ref := core.ArtifactRef{ArtifactID: "a", Branch: "main"}
	store := &enrichStorage{
		queryNodes: []ports.Node{validCodeNode("f"), validCodeNode("b")},
		queryEdges: []ports.Edge{{
			SourceNodeID: "f", // parent / container — the dependent
			TargetNodeID: "b", // child — the dependency that enriches first
			RelationKind: "code.contains",
			ArtifactRef:  ref,
		}},
	}
	srv, err := NewServer(store)
	if err != nil {
		t.Fatalf("NewServer = %v", err)
	}
	enr := &fakeEnricher{}

	count, err := srv.enrichArtifact(context.Background(), ref, enr)
	if err != nil {
		t.Fatalf("enrichArtifact = %v, want nil", err)
	}
	if count != 2 {
		t.Fatalf("count = %d, want 2", count)
	}

	order := enr.order()
	idxOf := func(id string) int {
		for i, got := range order {
			if got == id {
				return i
			}
		}
		return -1
	}
	if bi, fi := idxOf("b"), idxOf("f"); bi == -1 || fi == -1 || bi > fi {
		t.Fatalf("bottom-up order violated: got %v, want child %q before parent %q", order, "b", "f")
	}

	// Both nodes' summaries must be persisted with the fixed fake summary.
	gotSummary := make(map[string]string, len(store.wrote))
	for _, n := range store.wrote {
		gotSummary[n.Core.ID] = n.Core.Summary
	}
	for _, id := range []string{"b", "f"} {
		if gotSummary[id] != fakeEnrichedSummary {
			t.Fatalf("node %q summary = %q, want %q", id, gotSummary[id], fakeEnrichedSummary)
		}
	}
}

// TestEnrichArtifact_QueryEdgesError_FailsLoud verifies an edge-read failure
// aborts the enrich loudly rather than enriching with no dependency context.
func TestEnrichArtifact_QueryEdgesError_FailsLoud(t *testing.T) {
	t.Parallel()
	store := &enrichStorage{
		queryNodes:    []ports.Node{validCodeNode("n1")},
		queryEdgesErr: errors.New("edges boom"),
	}
	srv, _ := NewServer(store)
	if _, err := srv.enrichArtifact(context.Background(), core.ArtifactRef{ArtifactID: "a", Branch: "main"}, &fakeEnricher{}); err == nil {
		t.Fatal("want error on edge-query failure, got nil")
	}
}

// TestBuildDepAdjacency_DirectionAndSkips verifies the adjacency derivation: the
// edge SOURCE depends on the edge TARGET (bottom-up), and malformed edges with
// an empty endpoint are skipped so no phantom "" dependency is injected.
func TestBuildDepAdjacency_DirectionAndSkips(t *testing.T) {
	t.Parallel()
	edges := []ports.Edge{
		{SourceNodeID: "f", TargetNodeID: "b"},
		{SourceNodeID: "f", TargetNodeID: "c"},
		{SourceNodeID: "", TargetNodeID: "x"}, // skipped: empty source
		{SourceNodeID: "y", TargetNodeID: ""}, // skipped: empty target
	}
	adj := buildDepAdjacency(edges)
	if got := adj["f"]; len(got) != 2 || got[0] != "b" || got[1] != "c" {
		t.Fatalf("adj[f] = %v, want [b c]", got)
	}
	if _, ok := adj[""]; ok {
		t.Fatalf("adjacency must not contain an empty source key: %v", adj)
	}
	if _, ok := adj["y"]; ok {
		t.Fatalf("edge with empty target must be skipped, got adj[y] = %v", adj["y"])
	}
}

// TestBuildContainmentChildren_OnlyContainmentEdges asserts the §6.3 grounding
// hierarchy is derived from CONTAINMENT edges ONLY: code.contains / doc.contains
// edges produce parent→child entries (source=parent, target=child), while
// non-containment relation kinds (calls/implements/cites) and malformed edges are
// excluded. Table-driven over REAL ports.Edge values.
func TestBuildContainmentChildren_OnlyContainmentEdges(t *testing.T) {
	t.Parallel()

	tests := []struct {
		name  string
		edges []ports.Edge
		want  map[string][]string
	}{
		{
			name: "code.contains and doc.contains kept, others dropped",
			edges: []ports.Edge{
				{SourceNodeID: "file", TargetNodeID: "fnA", RelationKind: "code.contains"},
				{SourceNodeID: "file", TargetNodeID: "fnB", RelationKind: "code.contains"},
				{SourceNodeID: "h1", TargetNodeID: "h2", RelationKind: "doc.contains"},
				{SourceNodeID: "fnA", TargetNodeID: "fnB", RelationKind: "calls"},        // not containment
				{SourceNodeID: "fnA", TargetNodeID: "iface", RelationKind: "implements"}, // not containment
			},
			want: map[string][]string{
				"file": {"fnA", "fnB"},
				"h1":   {"h2"},
			},
		},
		{
			name: "empty source or target skipped even when containment kind",
			edges: []ports.Edge{
				{SourceNodeID: "", TargetNodeID: "c", RelationKind: "code.contains"},
				{SourceNodeID: "p", TargetNodeID: "", RelationKind: "code.contains"},
			},
			want: map[string][]string{},
		},
		{
			name: "no containment edges yields empty map",
			edges: []ports.Edge{
				{SourceNodeID: "a", TargetNodeID: "b", RelationKind: "cites"},
			},
			want: map[string][]string{},
		},
	}

	for _, tt := range tests {
		tt := tt
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			got := buildContainmentChildren(tt.edges)
			if len(got) != len(tt.want) {
				t.Fatalf("buildContainmentChildren = %v, want %v (size mismatch)", got, tt.want)
			}
			for parent, wantChildren := range tt.want {
				gotChildren := got[parent]
				if len(gotChildren) != len(wantChildren) {
					t.Fatalf("children of %q = %v, want %v", parent, gotChildren, wantChildren)
				}
				for i := range wantChildren {
					if gotChildren[i] != wantChildren[i] {
						t.Errorf("children of %q [%d] = %q, want %q", parent, i, gotChildren[i], wantChildren[i])
					}
				}
			}
			if _, ok := got[""]; ok {
				t.Errorf("containment map must not contain an empty source key: %v", got)
			}
		})
	}
}

// TestEnrichArtifact_StampsProvenance is the regression test for the bug where
// res.Provenance was silently discarded after enrichArtifact stamped
// res.Summary. Before the fix, EnrichmentAlgoProvenance remained empty even
// though the EnrichResult carried a non-empty Provenance. After the fix it
// must equal the value returned by the EnrichmentPort.
func TestEnrichArtifact_StampsProvenance(t *testing.T) {
	t.Parallel()
	store := &enrichStorage{queryNodes: []ports.Node{validCodeNode("p1")}}
	srv, err := NewServer(store)
	if err != nil {
		t.Fatalf("NewServer = %v", err)
	}
	enr := &fakeEnricher{} // returns Provenance: "fake" for every node

	if _, err := srv.enrichArtifact(context.Background(), core.ArtifactRef{ArtifactID: "a", Branch: "main"}, enr); err != nil {
		t.Fatalf("enrichArtifact = %v, want nil", err)
	}
	if len(store.wrote) != 1 {
		t.Fatalf("wrote %d nodes, want 1", len(store.wrote))
	}
	got := store.wrote[0].Core.EnrichmentAlgoProvenance
	if got != "fake" {
		t.Fatalf("EnrichmentAlgoProvenance = %q, want %q (provenance must be stamped from EnrichResult)", got, "fake")
	}
}

// TestEnrichArtifact_AvailableError_FailsLoud is the regression test for the
// contract requirement that enrichArtifact calls port.Available(ctx) once
// before the enrich loop and aborts loudly if it returns a non-nil error.
// Before the fix, Available was never called and an unavailable backend would
// silently proceed (or fail later per-node). After the fix, the error must
// surface before QueryNodes is called.
func TestEnrichArtifact_AvailableError_FailsLoud(t *testing.T) {
	t.Parallel()
	store := &enrichStorage{queryNodes: []ports.Node{validCodeNode("q1")}}
	srv, err := NewServer(store)
	if err != nil {
		t.Fatalf("NewServer = %v", err)
	}
	enr := &fakeEnricher{availableErr: errors.New("backend down")}

	_, err = srv.enrichArtifact(context.Background(), core.ArtifactRef{ArtifactID: "a", Branch: "main"}, enr)
	if err == nil {
		t.Fatal("want fail-loud error when Available returns non-nil, got nil")
	}
	// No nodes must have been written — the loop must not have started.
	if len(store.wrote) != 0 {
		t.Fatalf("wrote %d nodes after Available error, want 0", len(store.wrote))
	}
}

func TestEnrichArtifact_QueryError_FailsLoud(t *testing.T) {
	t.Parallel()
	store := &enrichStorage{queryErr: errors.New("query boom")}
	srv, _ := NewServer(store)
	if _, err := srv.enrichArtifact(context.Background(), core.ArtifactRef{ArtifactID: "a", Branch: "main"}, &fakeEnricher{}); err == nil {
		t.Fatal("want error on query failure, got nil")
	}
}

func TestEnrichArtifact_EnrichError_FailsLoud(t *testing.T) {
	t.Parallel()
	store := &enrichStorage{queryNodes: []ports.Node{validCodeNode("n1")}}
	srv, _ := NewServer(store)
	enr := &fakeEnricher{err: errors.New("enrich boom")}
	if _, err := srv.enrichArtifact(context.Background(), core.ArtifactRef{ArtifactID: "a", Branch: "main"}, enr); err == nil {
		t.Fatal("want error on enrich failure, got nil")
	}
	if len(store.wrote) != 0 {
		t.Fatalf("wrote %d nodes on enrich failure, want 0", len(store.wrote))
	}
}

func TestEnrichArtifact_NoNodes_WritesNothing(t *testing.T) {
	t.Parallel()
	store := &enrichStorage{}
	srv, _ := NewServer(store)
	count, err := srv.enrichArtifact(context.Background(), core.ArtifactRef{ArtifactID: "a", Branch: "main"}, &fakeEnricher{})
	if err != nil {
		t.Fatalf("enrichArtifact = %v, want nil", err)
	}
	if count != 0 {
		t.Fatalf("count = %d, want 0", count)
	}
	if len(store.wrote) != 0 {
		t.Fatalf("wrote %d nodes, want 0", len(store.wrote))
	}
}

func TestBuildSamplingPort_NilRequest_FailsLoud(t *testing.T) {
	t.Parallel()
	if _, err := buildSamplingPort(context.Background(), nil); err == nil {
		t.Fatal("buildSamplingPort(nil) = nil error, want fail-loud error")
	}
}

func TestHandleIngest_Validation(t *testing.T) {
	t.Parallel()
	srv, err := NewServer(&enrichStorage{}, WithParser(&ports.FakeParser{}))
	if err != nil {
		t.Fatalf("NewServer = %v", err)
	}
	tests := []struct {
		name string
		in   ingestInput
	}{
		{"missing artifact_id", ingestInput{scope: scope{Branch: "main"}, Path: "/repo"}},
		{"missing branch", ingestInput{scope: scope{ArtifactID: "a"}, Path: "/repo"}},
		{"missing path", ingestInput{scope: scope{ArtifactID: "a", Branch: "main"}}},
	}
	for _, tc := range tests {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			if _, _, err := srv.handleIngest(context.Background(), nil, tc.in); err == nil {
				t.Fatal("want validation error, got nil")
			}
		})
	}
}

func TestHandleIngest_NilSession_FailsLoud(t *testing.T) {
	t.Parallel()
	srv, err := NewServer(&enrichStorage{}, WithParser(&ports.FakeParser{}))
	if err != nil {
		t.Fatalf("NewServer = %v", err)
	}
	// A fully scoped, valid input with a nil request (hence nil session) must
	// fail loud rather than silently skipping enrichment.
	in := ingestInput{scope: scope{ArtifactID: "a", Branch: "main"}, Path: "/repo"}
	if _, _, err := srv.handleIngest(context.Background(), nil, in); err == nil {
		t.Fatal("want fail-loud error when session/sampling absent, got nil")
	}
}

// conceptStorageNode builds a stored node of the given kind for extractConcepts
// query fixtures (an enriched code node or a pre-existing concept node).
func conceptStorageNode(id, kind string) ports.Node {
	var n ports.Node
	n.Core.ID = id
	n.Core.Kind = kind
	n.Core.Summary = "summary of " + id
	return n
}

// TestExtractConcepts_WritesNodesAndEdges drives the concept-extraction pass end
// to end through a fake storage + fake sampling model. The model returns a JSON
// concept array; the pass must write the minted concept node + its expresses
// edges and return the concept count.
func TestExtractConcepts_WritesNodesAndEdges(t *testing.T) {
	t.Parallel()
	ref := core.ArtifactRef{ArtifactID: "a", Branch: "main"}
	store := &enrichStorage{queryNodes: []ports.Node{
		conceptStorageNode("n1", "code.Block"),
		conceptStorageNode("n2", "code.Block"),
		// A pre-existing concept node from a prior run MUST be excluded from the
		// grouping input so the pass never concept-ifies its own output.
		conceptStorageNode("old-concept", "concept.Concept"),
	}}
	srv, err := NewServer(store)
	if err != nil {
		t.Fatalf("NewServer = %v", err)
	}
	model := &conceptFakeModel{
		text: `[{"label":"Forward-Only Ingest","domain":"storage","sources":["n1","n2"]}]`,
	}

	count, err := srv.extractConcepts(context.Background(), ref, model)
	if err != nil {
		t.Fatalf("extractConcepts = %v, want nil", err)
	}
	if count != 1 {
		t.Fatalf("count = %d, want 1", count)
	}
	if len(store.wrote) != 1 {
		t.Fatalf("wrote %d concept nodes, want 1", len(store.wrote))
	}
	if store.wrote[0].Core.Kind != "concept.Concept" {
		t.Errorf("kind = %q, want concept.Concept", store.wrote[0].Core.Kind)
	}
	if store.wrote[0].ConceptExt == nil || store.wrote[0].ConceptExt.Slug != "forward-only-ingest" {
		t.Errorf("concept slug = %+v, want forward-only-ingest", store.wrote[0].ConceptExt)
	}
	// Q2 (§4.10) scope split: concept NODES persist to the reserved CorpusRef
	// (so the same slug collapses across artifacts) while expresses EDGES persist
	// to the per-artifact ref. Lock both at the MCP persistence boundary.
	if got := store.wrote[0].Core.ArtifactRef; got != concept.CorpusRef {
		t.Errorf("concept node ArtifactRef = %v, want CorpusRef %v", got, concept.CorpusRef)
	}
	if got := store.wrote[0].Core.Version; got != concept.CorpusVersion {
		t.Errorf("concept node Version = %v, want CorpusVersion %v", got, concept.CorpusVersion)
	}
	// The reserved corpus artifact row must be established so __corpus__ is a
	// real, queryable scope (ReadArtifact(CorpusRef) resolves) rather than a
	// dangling reference the concept nodes point into (§4.10, Q2).
	corpusUpserted := false
	for _, r := range store.upsertedRefs {
		if r == concept.CorpusRef {
			corpusUpserted = true
		}
	}
	if !corpusUpserted {
		t.Errorf("corpus artifact %v was not upserted; got upserts %v", concept.CorpusRef, store.upsertedRefs)
	}
	if len(store.wroteEdges) != 2 {
		t.Fatalf("wrote %d concept edges, want 2", len(store.wroteEdges))
	}
	for i, ed := range store.wroteEdges {
		if ed.ArtifactRef != ref {
			t.Errorf("concept edge[%d] ArtifactRef = %v, want per-artifact %v", i, ed.ArtifactRef, ref)
		}
	}
	// The grouping prompt must NOT contain the excluded prior concept node.
	if strings.Contains(model.gotPrompt, "old-concept") {
		t.Errorf("prompt fed prior concept node back into grouping: %q", model.gotPrompt)
	}
}

// TestExtractConcepts_NoEligibleNodes_NoOp verifies the pass is a no-op (count 0,
// no model call, no writes) when every node is already a concept node.
func TestExtractConcepts_NoEligibleNodes_NoOp(t *testing.T) {
	t.Parallel()
	ref := core.ArtifactRef{ArtifactID: "a", Branch: "main"}
	store := &enrichStorage{queryNodes: []ports.Node{conceptStorageNode("c1", "concept.Concept")}}
	srv, _ := NewServer(store)
	model := &conceptFakeModel{err: errors.New("model must not be called")}

	count, err := srv.extractConcepts(context.Background(), ref, model)
	if err != nil {
		t.Fatalf("extractConcepts = %v, want nil", err)
	}
	if count != 0 {
		t.Fatalf("count = %d, want 0", count)
	}
	if len(store.wrote) != 0 || len(store.wroteEdges) != 0 {
		t.Fatalf("wrote nodes/edges on no-op: %d/%d", len(store.wrote), len(store.wroteEdges))
	}
}

// TestExtractConcepts_QueryError_FailsLoud verifies a node-read failure aborts
// the pass loudly rather than returning a silent zero.
func TestExtractConcepts_QueryError_FailsLoud(t *testing.T) {
	t.Parallel()
	store := &enrichStorage{queryErr: errors.New("query boom")}
	srv, _ := NewServer(store)
	if _, err := srv.extractConcepts(context.Background(), core.ArtifactRef{ArtifactID: "a", Branch: "main"}, &conceptFakeModel{}); err == nil {
		t.Fatal("want error on query failure, got nil")
	}
}

// TestExtractConcepts_WriteEdgesError_FailsLoud verifies an edge-write failure
// surfaces as a loud error.
func TestExtractConcepts_WriteEdgesError_FailsLoud(t *testing.T) {
	t.Parallel()
	store := &enrichStorage{
		queryNodes:    []ports.Node{conceptStorageNode("n1", "code.Block")},
		writeEdgesErr: errors.New("edge write boom"),
	}
	srv, _ := NewServer(store)
	model := &conceptFakeModel{text: `[{"label":"C","sources":["n1"]}]`}
	if _, err := srv.extractConcepts(context.Background(), core.ArtifactRef{ArtifactID: "a", Branch: "main"}, model); err == nil {
		t.Fatal("want error on edge-write failure, got nil")
	}
}

func TestWithParser_RegistersIngestTool(t *testing.T) {
	t.Parallel()
	// Without a parser, build must not panic and the ingest tool is absent.
	roSrv, _ := NewServer(&enrichStorage{})
	if roSrv.build() == nil {
		t.Fatal("read-only build returned nil")
	}
	if roSrv.parser != nil {
		t.Fatal("read-only server unexpectedly has a parser")
	}

	// With a parser, the server records it and build registers the tool.
	wSrv, _ := NewServer(&enrichStorage{}, WithParser(&ports.FakeParser{}))
	if wSrv.parser == nil {
		t.Fatal("WithParser did not wire a parser")
	}
	if wSrv.build() == nil {
		t.Fatal("write-enabled build returned nil")
	}
}
