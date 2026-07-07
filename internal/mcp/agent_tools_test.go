package mcp

import (
	"context"
	"errors"
	"fmt"
	"strconv"
	"testing"

	"github.com/evanmschultz/hylla/internal/concept"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// agentStore is a canned-data StoragePort double for the agent-driven enrichment
// tools. Every read method returns a preset slice/map; write methods RECORD their
// input for assertion. It never simulates storage-side behaviour EXCEPT the one
// piece under test — cursor pagination: QueryNodes / QueryEdges honour the
// query's Limit + Cursor and serve the preset slice one page at a time (offset =
// the base-10 Cursor, exactly the DGraph adapter's encoding), so a drain loop is
// exercised end-to-end. A Limit <= 0 falls back to returning the whole slice (the
// pre-pagination behaviour the older tests rely on). QueryEdges returns the same
// preset slice regardless of the source/target filters (buildContainmentChildren
// keys on the edge source, so the caller still gets only the queried node's
// children), and ReadNode is a plain map lookup that surfaces ErrArtifactNotFound
// on a miss.
type agentStore struct {
	nodes         []ports.Node
	nodesByID     map[string]ports.Node
	edges         []ports.Edge
	queryNodesErr error
	queryEdgesErr error
	readErr       error

	wroteNodes    []ports.Node
	wroteEdges    []ports.Edge
	writeNodesErr error
	writeEdgesErr error
	upserted      []core.ArtifactRef
}

// pageCursorOffset decodes the base-10 offset cursor the drain loop passes,
// mirroring the DGraph adapter's parseCursor (empty == 0). It panics on a
// malformed cursor because the production drain only ever emits strconv.Itoa
// output — a bad cursor here means the code under test broke its own contract.
func pageCursorOffset(cursor string) int {
	if cursor == "" {
		return 0
	}
	n, err := strconv.Atoi(cursor)
	if err != nil {
		panic(fmt.Sprintf("agentStore: malformed cursor %q: %v", cursor, err))
	}
	return n
}

// pageSlice returns the [offset, offset+limit) window of s per the Limit/Cursor
// on the query, replicating the adapter's first/offset pagination. A limit <= 0
// returns the whole slice unchanged (legacy single-shot behaviour).
func pageSlice[T any](s []T, limit int, cursor string) []T {
	if limit <= 0 {
		return s
	}
	offset := pageCursorOffset(cursor)
	if offset >= len(s) {
		return nil
	}
	end := offset + limit
	if end > len(s) {
		end = len(s)
	}
	return s[offset:end]
}

func (f *agentStore) QueryNodes(_ context.Context, q ports.NodeQuery) ([]ports.Node, error) {
	if f.queryNodesErr != nil {
		return nil, f.queryNodesErr
	}
	return pageSlice(f.nodes, q.Limit, q.Cursor), nil
}

func (f *agentStore) QueryEdges(_ context.Context, q ports.EdgeQuery) ([]ports.Edge, error) {
	if f.queryEdgesErr != nil {
		return nil, f.queryEdgesErr
	}
	return pageSlice(f.edges, q.Limit, q.Cursor), nil
}

func (f *agentStore) ReadNode(_ context.Context, _ core.ArtifactRef, id string) (ports.Node, error) {
	if f.readErr != nil {
		return ports.Node{}, f.readErr
	}
	n, ok := f.nodesByID[id]
	if !ok {
		return ports.Node{}, ports.ErrArtifactNotFound
	}
	return n, nil
}

func (f *agentStore) WriteNodes(_ context.Context, nodes []ports.Node) error {
	if f.writeNodesErr != nil {
		return f.writeNodesErr
	}
	f.wroteNodes = append(f.wroteNodes, nodes...)
	return nil
}

func (f *agentStore) WriteEdges(_ context.Context, edges []ports.Edge) error {
	if f.writeEdgesErr != nil {
		return f.writeEdgesErr
	}
	f.wroteEdges = append(f.wroteEdges, edges...)
	return nil
}

func (f *agentStore) UpsertArtifact(_ context.Context, ref core.ArtifactRef, _ ports.ArtifactMeta) error {
	f.upserted = append(f.upserted, ref)
	return nil
}

// --- interface satisfiers (unused by these tests) ---

func (f *agentStore) DeleteArtifact(context.Context, core.ArtifactRef) error { return nil }
func (f *agentStore) WriteNode(context.Context, ports.Node) error            { return nil }
func (f *agentStore) WriteEdge(context.Context, ports.Edge) error            { return nil }
func (f *agentStore) ReadArtifact(context.Context, core.ArtifactRef) (ports.ArtifactMeta, error) {
	return ports.ArtifactMeta{}, nil
}
func (f *agentStore) DeleteNodesByFilePath(context.Context, core.ArtifactRef, []string) error {
	return nil
}
func (f *agentStore) ListArtifacts(context.Context) ([]core.ArtifactRef, error) { return nil, nil }
func (f *agentStore) Close() error                                              { return nil }

// agentNode builds a code node fixture with the given id/summary/status.
func agentNode(id, kind, summary, status string) ports.Node {
	var n ports.Node
	n.Core.ID = id
	n.Core.Kind = kind
	n.Core.Summary = summary
	n.Core.EnrichmentStatus = status
	return n
}

// containsEdge builds a code.contains parent→child edge fixture.
func containsEdge(parent, child string) ports.Edge {
	return ports.Edge{SourceNodeID: parent, TargetNodeID: child, RelationKind: "code.contains"}
}

const testRefBranch = "main"

func testRef() core.ArtifactRef { return core.ArtifactRef{ArtifactID: "a", Branch: testRefBranch} }

// --- containmentReadiness (pure) ---

func TestContainmentReadiness(t *testing.T) {
	t.Parallel()
	byID := map[string]ports.Node{
		"sum":   agentNode("sum", "code.Block", "has summary", ports.EnrichmentStatusEnriched),
		"inel":  agentNode("inel", "code.Block", "", ports.EnrichmentStatusIneligible),
		"empty": agentNode("empty", "code.Block", "", ""),
	}
	tests := []struct {
		name     string
		children []string
		want     []string
	}{
		{"no children", nil, nil},
		{"summarized child satisfied", []string{"sum"}, nil},
		{"ineligible child satisfied", []string{"inel"}, nil},
		{"empty-summary child unsummarized", []string{"empty"}, []string{"empty"}},
		{"absent child unsummarized", []string{"ghost"}, []string{"ghost"}},
		{"unsummarized sorted deterministically", []string{"z-empty", "empty"}, []string{"empty", "z-empty"}},
	}
	for _, tc := range tests {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got := containmentReadiness(tc.children, byID)
			if len(got) != len(tc.want) {
				t.Fatalf("containmentReadiness = %v, want %v", got, tc.want)
			}
			for i := range tc.want {
				if got[i] != tc.want[i] {
					t.Errorf("[%d] = %q, want %q", i, got[i], tc.want[i])
				}
			}
		})
	}
}

// --- hylla_enrichment_context ---

func TestHandleEnrichmentContext_ReadyWithChildren(t *testing.T) {
	t.Parallel()
	parent := agentNode("f", "code.File", "", "")
	parent.Core.Content = "file body text"
	child := agentNode("b", "code.Block", "child summary", ports.EnrichmentStatusEnriched)
	store := &agentStore{
		nodes:     []ports.Node{parent, child},
		nodesByID: map[string]ports.Node{"f": parent, "b": child},
		edges:     []ports.Edge{containsEdge("f", "b")},
	}
	srv, _ := NewServer(store)

	_, out, err := srv.handleEnrichmentContext(context.Background(),
		nil, enrichmentContextInput{scope: scope{ArtifactID: "a", Branch: "main"}, NodeID: "f"})
	if err != nil {
		t.Fatalf("handleEnrichmentContext = %v, want nil", err)
	}
	if !out.Ready {
		t.Errorf("Ready = false, want true (child is summarized)")
	}
	if len(out.Unsummarized) != 0 {
		t.Errorf("Unsummarized = %v, want empty", out.Unsummarized)
	}
	if out.Node.Content != "file body text" {
		t.Errorf("Node.Content = %q, want stored text", out.Node.Content)
	}
	if len(out.Children) != 1 || out.Children[0].ID != "b" || out.Children[0].Summary != "child summary" {
		t.Errorf("Children = %+v, want one summarized child b", out.Children)
	}
}

func TestHandleEnrichmentContext_ContentFallsBackToFilePath(t *testing.T) {
	t.Parallel()
	// A locator-only code node has no stored Content: content must fall back to
	// FilePath so the agent reads the file itself (never fabricated).
	n := agentNode("code", "code.Block", "", "")
	n.Core.FilePath = "pkg/code.go"
	store := &agentStore{nodes: []ports.Node{n}, nodesByID: map[string]ports.Node{"code": n}}
	srv, _ := NewServer(store)

	_, out, err := srv.handleEnrichmentContext(context.Background(),
		nil, enrichmentContextInput{scope: scope{ArtifactID: "a", Branch: "main"}, NodeID: "code"})
	if err != nil {
		t.Fatalf("handleEnrichmentContext = %v, want nil", err)
	}
	if out.Node.Content != "pkg/code.go" {
		t.Errorf("Node.Content = %q, want file path fallback", out.Node.Content)
	}
	if !out.Ready {
		t.Errorf("Ready = false, want true (no children)")
	}
}

func TestHandleEnrichmentContext_UnsummarizedChild(t *testing.T) {
	t.Parallel()
	parent := agentNode("f", "code.File", "", "")
	child := agentNode("b", "code.Block", "", "") // empty summary
	store := &agentStore{
		nodes:     []ports.Node{parent, child},
		nodesByID: map[string]ports.Node{"f": parent, "b": child},
		edges:     []ports.Edge{containsEdge("f", "b")},
	}
	srv, _ := NewServer(store)

	_, out, err := srv.handleEnrichmentContext(context.Background(),
		nil, enrichmentContextInput{scope: scope{ArtifactID: "a", Branch: "main"}, NodeID: "f"})
	if err != nil {
		t.Fatalf("handleEnrichmentContext = %v, want nil", err)
	}
	if out.Ready {
		t.Errorf("Ready = true, want false (child b unsummarized)")
	}
	if len(out.Unsummarized) != 1 || out.Unsummarized[0] != "b" {
		t.Errorf("Unsummarized = %v, want [b]", out.Unsummarized)
	}
}

func TestHandleEnrichmentContext_UnknownNode_FailsLoud(t *testing.T) {
	t.Parallel()
	store := &agentStore{nodesByID: map[string]ports.Node{}}
	srv, _ := NewServer(store)
	if _, _, err := srv.handleEnrichmentContext(context.Background(),
		nil, enrichmentContextInput{scope: scope{ArtifactID: "a", Branch: "main"}, NodeID: "ghost"}); err == nil {
		t.Fatal("want fail-loud error for unknown node, got nil")
	}
}

func TestHandleEnrichmentContext_Validation(t *testing.T) {
	t.Parallel()
	srv, _ := NewServer(&agentStore{})
	tests := []enrichmentContextInput{
		{scope: scope{Branch: "main"}, NodeID: "n"},     // missing artifact_id
		{scope: scope{ArtifactID: "a", Branch: "main"}}, // missing node_id
	}
	for _, in := range tests {
		if _, _, err := srv.handleEnrichmentContext(context.Background(), nil, in); err == nil {
			t.Fatalf("want validation error for %+v, got nil", in)
		}
	}
}

// --- hylla_submit_summary ---

func TestHandleSubmitSummary_Happy(t *testing.T) {
	t.Parallel()
	parent := agentNode("f", "code.File", "", "")
	child := agentNode("b", "code.Block", "child summary", ports.EnrichmentStatusEnriched)
	store := &agentStore{
		nodes:     []ports.Node{parent, child},
		nodesByID: map[string]ports.Node{"f": parent, "b": child},
		edges:     []ports.Edge{containsEdge("f", "b")},
	}
	srv, _ := NewServer(store)

	_, out, err := srv.handleSubmitSummary(context.Background(),
		nil, submitSummaryInput{scope: scope{ArtifactID: "a", Branch: "main"}, NodeID: "f", Summary: "parent summary"})
	if err != nil {
		t.Fatalf("handleSubmitSummary = %v, want nil", err)
	}
	if !out.OK || out.NodeID != "f" {
		t.Errorf("out = %+v, want {f true}", out)
	}
	if len(store.wroteNodes) != 1 {
		t.Fatalf("wrote %d nodes, want 1", len(store.wroteNodes))
	}
	w := store.wroteNodes[0]
	if w.Core.Summary != "parent summary" {
		t.Errorf("summary = %q, want parent summary", w.Core.Summary)
	}
	if w.Core.EnrichmentAlgoProvenance != agentSummaryProvenance {
		t.Errorf("provenance = %q, want %q", w.Core.EnrichmentAlgoProvenance, agentSummaryProvenance)
	}
	if w.Core.EnrichmentStatus != ports.EnrichmentStatusEnriched {
		t.Errorf("status = %q, want %q", w.Core.EnrichmentStatus, ports.EnrichmentStatusEnriched)
	}
}

func TestHandleSubmitSummary_GateRefusal(t *testing.T) {
	t.Parallel()
	parent := agentNode("f", "code.File", "", "")
	child := agentNode("b", "code.Block", "", "") // unsummarized child
	store := &agentStore{
		nodes:     []ports.Node{parent, child},
		nodesByID: map[string]ports.Node{"f": parent, "b": child},
		edges:     []ports.Edge{containsEdge("f", "b")},
	}
	srv, _ := NewServer(store)

	if _, _, err := srv.handleSubmitSummary(context.Background(),
		nil, submitSummaryInput{scope: scope{ArtifactID: "a", Branch: "main"}, NodeID: "f", Summary: "parent"}); err == nil {
		t.Fatal("want gate-refusal error, got nil")
	}
	if len(store.wroteNodes) != 0 {
		t.Errorf("wrote %d nodes on gate refusal, want 0", len(store.wroteNodes))
	}
}

func TestHandleSubmitSummary_EmptySummary_FailsLoud(t *testing.T) {
	t.Parallel()
	srv, _ := NewServer(&agentStore{})
	if _, _, err := srv.handleSubmitSummary(context.Background(),
		nil, submitSummaryInput{scope: scope{ArtifactID: "a", Branch: "main"}, NodeID: "f", Summary: "   "}); err == nil {
		t.Fatal("want error for empty summary, got nil")
	}
}

func TestHandleSubmitSummary_UnknownNode_FailsLoud(t *testing.T) {
	t.Parallel()
	store := &agentStore{nodesByID: map[string]ports.Node{}}
	srv, _ := NewServer(store)
	if _, _, err := srv.handleSubmitSummary(context.Background(),
		nil, submitSummaryInput{scope: scope{ArtifactID: "a", Branch: "main"}, NodeID: "ghost", Summary: "x"}); err == nil {
		t.Fatal("want fail-loud error for unknown node, got nil")
	}
}

func TestHandleSubmitSummary_MissingNodeID(t *testing.T) {
	t.Parallel()
	srv, _ := NewServer(&agentStore{})
	if _, _, err := srv.handleSubmitSummary(context.Background(),
		nil, submitSummaryInput{scope: scope{ArtifactID: "a", Branch: "main"}, Summary: "x"}); err == nil {
		t.Fatal("want error for missing node_id, got nil")
	}
}

// --- hylla_submit_concepts ---

func TestHandleSubmitConcepts_Mints(t *testing.T) {
	t.Parallel()
	ref := testRef()
	store := &agentStore{nodes: []ports.Node{
		agentNode("n1", "code.Block", "s1", ports.EnrichmentStatusEnriched),
		agentNode("n2", "code.Block", "s2", ports.EnrichmentStatusEnriched),
		// A prior concept node must be excluded from the eligible set an agent may
		// reference (it lives in corpus scope, not this artifact's surface).
		agentNode("old", "concept.Concept", "prior", ""),
	}}
	srv, _ := NewServer(store)

	_, out, err := srv.handleSubmitConcepts(context.Background(),
		nil, submitConceptsInput{
			scope:    scope{ArtifactID: "a", Branch: "main"},
			Concepts: []submitConceptSubmission{{Label: "Scope Gate", NodeIDs: []string{"n1", "n2"}}},
		})
	if err != nil {
		t.Fatalf("handleSubmitConcepts = %v, want nil", err)
	}
	if out.ConceptCount != 1 || out.EdgeCount != 2 {
		t.Fatalf("out = %+v, want {1 2}", out)
	}
	if len(store.wroteNodes) != 1 || store.wroteNodes[0].Core.Kind != "concept.Concept" {
		t.Fatalf("wroteNodes = %+v, want one concept node", store.wroteNodes)
	}
	if ce := store.wroteNodes[0].ConceptExt; ce == nil || ce.Slug != "scope-gate" {
		t.Errorf("concept slug = %+v, want scope-gate", store.wroteNodes[0].ConceptExt)
	}
	if got := store.wroteNodes[0].Core.ArtifactRef; got != concept.CorpusRef {
		t.Errorf("concept node ref = %v, want CorpusRef", got)
	}
	if len(store.wroteEdges) != 2 {
		t.Fatalf("wrote %d edges, want 2", len(store.wroteEdges))
	}
	for i, e := range store.wroteEdges {
		if e.ArtifactRef != ref {
			t.Errorf("edge[%d] ref = %v, want per-artifact %v", i, e.ArtifactRef, ref)
		}
	}
	corpusUpserted := false
	for _, r := range store.upserted {
		if r == concept.CorpusRef {
			corpusUpserted = true
		}
	}
	if !corpusUpserted {
		t.Errorf("corpus artifact not upserted; got %v", store.upserted)
	}
}

func TestHandleSubmitConcepts_UnknownNode_FailsLoud(t *testing.T) {
	t.Parallel()
	store := &agentStore{nodes: []ports.Node{agentNode("n1", "code.Block", "s1", "")}}
	srv, _ := NewServer(store)
	if _, _, err := srv.handleSubmitConcepts(context.Background(),
		nil, submitConceptsInput{
			scope:    scope{ArtifactID: "a", Branch: "main"},
			Concepts: []submitConceptSubmission{{Label: "C", NodeIDs: []string{"nope"}}},
		}); err == nil {
		t.Fatal("want fail-loud error for unknown node id, got nil")
	}
	if len(store.wroteNodes) != 0 {
		t.Errorf("wrote %d nodes on validation failure, want 0", len(store.wroteNodes))
	}
}

func TestHandleSubmitConcepts_EmptyLabel_FailsLoud(t *testing.T) {
	t.Parallel()
	store := &agentStore{nodes: []ports.Node{agentNode("n1", "code.Block", "s1", "")}}
	srv, _ := NewServer(store)
	if _, _, err := srv.handleSubmitConcepts(context.Background(),
		nil, submitConceptsInput{
			scope:    scope{ArtifactID: "a", Branch: "main"},
			Concepts: []submitConceptSubmission{{Label: "  ", NodeIDs: []string{"n1"}}},
		}); err == nil {
		t.Fatal("want fail-loud error for empty label, got nil")
	}
}

func TestHandleSubmitConcepts_QueryError_FailsLoud(t *testing.T) {
	t.Parallel()
	store := &agentStore{queryNodesErr: errors.New("query boom")}
	srv, _ := NewServer(store)
	if _, _, err := srv.handleSubmitConcepts(context.Background(),
		nil, submitConceptsInput{
			scope:    scope{ArtifactID: "a", Branch: "main"},
			Concepts: []submitConceptSubmission{{Label: "C", NodeIDs: []string{"n1"}}},
		}); err == nil {
		t.Fatal("want fail-loud error on node-query failure, got nil")
	}
}

func TestHandleSubmitConcepts_Validation(t *testing.T) {
	t.Parallel()
	srv, _ := NewServer(&agentStore{})
	if _, _, err := srv.handleSubmitConcepts(context.Background(),
		nil, submitConceptsInput{scope: scope{Branch: "main"}}); err == nil {
		t.Fatal("want validation error for missing artifact_id, got nil")
	}
}

func TestHandleSubmitConcepts_EmptyConcepts_FailsLoud(t *testing.T) {
	t.Parallel()
	srv, _ := NewServer(&agentStore{})
	_, _, err := srv.handleSubmitConcepts(context.Background(),
		nil, submitConceptsInput{
			scope:    scope{ArtifactID: "a", Branch: "main"},
			Concepts: []submitConceptSubmission{},
		})
	if err == nil {
		t.Fatal("want fail-loud error for empty concepts, got nil")
	}
}

// --- pagination drain (regression: >100 containment children) ---

// bigContainmentStore builds an agentStore for a parent with childCount
// containment children, every child summarized. It exercises the drain loop:
// the fake serves nodes AND edges one agentQueryPageSize page per Cursor call,
// so a helper that reads only the first page (the pre-fix bug) sees a truncated
// child set and reports phantom "unsummarized" children.
func bigContainmentStore(parentID string, childCount int) *agentStore {
	parent := agentNode(parentID, "doc.Doc", "", "")
	nodes := []ports.Node{parent}
	nodesByID := map[string]ports.Node{parentID: parent}
	edges := make([]ports.Edge, 0, childCount)
	for i := 0; i < childCount; i++ {
		id := fmt.Sprintf("page-%04d", i)
		child := agentNode(id, "doc.Page", "child summary", ports.EnrichmentStatusEnriched)
		nodes = append(nodes, child)
		nodesByID[id] = child
		edges = append(edges, ports.Edge{
			SourceNodeID: parentID,
			TargetNodeID: id,
			RelationKind: "doc.contains",
		})
	}
	return &agentStore{nodes: nodes, nodesByID: nodesByID, edges: edges}
}

func TestHandleEnrichmentContext_DrainsBeyondPageCap(t *testing.T) {
	t.Parallel()
	const childCount = 150 // > agentQueryPageSize (100) => multi-page drain.
	store := bigContainmentStore("doc", childCount)
	srv, _ := NewServer(store)

	_, out, err := srv.handleEnrichmentContext(context.Background(),
		nil, enrichmentContextInput{scope: scope{ArtifactID: "a", Branch: "main"}, NodeID: "doc"})
	if err != nil {
		t.Fatalf("handleEnrichmentContext = %v, want nil", err)
	}
	if len(out.Children) != childCount {
		t.Errorf("Children = %d, want %d (all pages drained, not just the first)", len(out.Children), childCount)
	}
	if !out.Ready {
		t.Errorf("Ready = false, want true (every child summarized)")
	}
	if len(out.Unsummarized) != 0 {
		t.Errorf("Unsummarized = %v, want empty (no phantom truncated children)", out.Unsummarized)
	}
}

func TestHandleSubmitSummary_DrainsBeyondPageCap(t *testing.T) {
	t.Parallel()
	const childCount = 150 // > agentQueryPageSize (100) => multi-page drain.
	store := bigContainmentStore("doc", childCount)
	srv, _ := NewServer(store)

	_, out, err := srv.handleSubmitSummary(context.Background(),
		nil, submitSummaryInput{scope: scope{ArtifactID: "a", Branch: "main"}, NodeID: "doc", Summary: "parent summary"})
	if err != nil {
		t.Fatalf("handleSubmitSummary = %v, want nil (gate passes when all 150 children summarized)", err)
	}
	if !out.OK || out.NodeID != "doc" {
		t.Errorf("out = %+v, want {doc true}", out)
	}
	if len(store.wroteNodes) != 1 || store.wroteNodes[0].Core.Summary != "parent summary" {
		t.Errorf("wroteNodes = %+v, want the parent summary persisted", store.wroteNodes)
	}
}
