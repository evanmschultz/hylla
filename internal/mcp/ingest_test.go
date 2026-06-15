package mcp

import (
	"context"
	"errors"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// enrichStorage is a fake StoragePort that returns canned QueryNodes results and
// records the nodes WriteNodes receives, so enrichArtifact's read→enrich→write
// flow can be asserted end to end.
type enrichStorage struct {
	queryNodes []ports.Node
	queryErr   error

	wrote    []ports.Node
	writeErr error
}

func (f *enrichStorage) QueryNodes(_ context.Context, _ ports.NodeQuery) ([]ports.Node, error) {
	return f.queryNodes, f.queryErr
}

func (f *enrichStorage) QueryEdges(context.Context, ports.EdgeQuery) ([]ports.Edge, error) {
	return nil, nil
}

func (f *enrichStorage) WriteNodes(_ context.Context, nodes []ports.Node) error {
	if f.writeErr != nil {
		return f.writeErr
	}
	f.wrote = append(f.wrote, nodes...)
	return nil
}

// --- interface satisfiers (unused by these tests) ---

func (f *enrichStorage) UpsertArtifact(context.Context, core.ArtifactRef, ports.ArtifactMeta) error {
	return nil
}
func (f *enrichStorage) DeleteArtifact(context.Context, core.ArtifactRef) error { return nil }
func (f *enrichStorage) WriteNode(context.Context, ports.Node) error            { return nil }
func (f *enrichStorage) WriteEdge(context.Context, ports.Edge) error            { return nil }
func (f *enrichStorage) WriteEdges(context.Context, []ports.Edge) error         { return nil }
func (f *enrichStorage) ReadNode(context.Context, core.ArtifactRef, string) (ports.Node, error) {
	return ports.Node{}, nil
}
func (f *enrichStorage) ReadArtifact(context.Context, core.ArtifactRef) (ports.ArtifactMeta, error) {
	return ports.ArtifactMeta{}, nil
}
func (f *enrichStorage) Close() error { return nil }

// fakeEnricher is a fake ports.EnrichmentPort that returns a summary derived
// from the node id, or a canned error.
//
//   - availableErr: returned by Available; non-nil simulates backend-down probe.
//   - err: returned by Enrich for every call.
type fakeEnricher struct {
	availableErr error
	err          error
	seen         []string
}

// Available returns availableErr, simulating a backend availability probe per
// the EnrichmentPort contract (§1.1.20).
func (e *fakeEnricher) Available(_ context.Context) error { return e.availableErr }

func (e *fakeEnricher) Enrich(_ context.Context, nc ports.NodeContext) (ports.EnrichResult, error) {
	if e.err != nil {
		return ports.EnrichResult{}, e.err
	}
	e.seen = append(e.seen, nc.Node.Core.ID)
	return ports.EnrichResult{Summary: "summary-" + nc.Node.Core.ID, Provenance: "fake"}, nil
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
		if n.Core.Summary != "summary-"+n.Core.ID {
			t.Fatalf("node %q summary = %q, want %q", n.Core.ID, n.Core.Summary, "summary-"+n.Core.ID)
		}
		if n.Core.EnrichmentStatus != ports.EnrichmentStatusEnriched {
			t.Fatalf("node %q status = %q, want %q", n.Core.ID, n.Core.EnrichmentStatus, ports.EnrichmentStatusEnriched)
		}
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
