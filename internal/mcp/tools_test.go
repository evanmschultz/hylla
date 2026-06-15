package mcp

import (
	"context"
	"errors"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// fakeStorage is a thin in-memory pass-through fake implementing
// ports.StoragePort. It records the read-method arguments it receives and
// returns caller-supplied canned results, so handler tests can assert that tool
// inputs map onto StoragePort calls and StoragePort results map back onto tool
// output. Only the READ methods are exercised; the write/lifecycle methods are
// no-op satisfiers for the interface.
type fakeStorage struct {
	// gotQuery records the last QueryNodes argument.
	gotQuery ports.NodeQuery
	// queryNodes is the canned QueryNodes result.
	queryNodes []ports.Node
	// queryErr is the canned QueryNodes error.
	queryErr error

	// gotReadRef / gotReadID record the last ReadNode arguments.
	gotReadRef core.ArtifactRef
	gotReadID  string
	// readNode is the canned ReadNode result.
	readNode ports.Node
	// readErr is the canned ReadNode error.
	readErr error

	// gotArtifactRef records the last ReadArtifact argument.
	gotArtifactRef core.ArtifactRef
	// artifact is the canned ReadArtifact result.
	artifact ports.ArtifactMeta
	// artifactErr is the canned ReadArtifact error.
	artifactErr error
}

func (f *fakeStorage) QueryNodes(_ context.Context, q ports.NodeQuery) ([]ports.Node, error) {
	f.gotQuery = q
	return f.queryNodes, f.queryErr
}

func (f *fakeStorage) ReadNode(_ context.Context, ref core.ArtifactRef, id string) (ports.Node, error) {
	f.gotReadRef = ref
	f.gotReadID = id
	return f.readNode, f.readErr
}

func (f *fakeStorage) ReadArtifact(_ context.Context, ref core.ArtifactRef) (ports.ArtifactMeta, error) {
	f.gotArtifactRef = ref
	return f.artifact, f.artifactErr
}

// --- interface satisfiers (unused by these tests) ---

func (f *fakeStorage) UpsertArtifact(context.Context, core.ArtifactRef, ports.ArtifactMeta) error {
	return nil
}
func (f *fakeStorage) DeleteArtifact(context.Context, core.ArtifactRef) error { return nil }
func (f *fakeStorage) WriteNode(context.Context, ports.Node) error            { return nil }
func (f *fakeStorage) WriteNodes(context.Context, []ports.Node) error         { return nil }
func (f *fakeStorage) WriteEdge(context.Context, ports.Edge) error            { return nil }
func (f *fakeStorage) WriteEdges(context.Context, []ports.Edge) error         { return nil }
func (f *fakeStorage) Close() error                                           { return nil }

// node builds a minimal ports.Node for fixtures.
func node(id, kind string) ports.Node {
	return ports.Node{Core: ports.NodeCore{ID: id, Kind: kind, Summary: "s-" + id}}
}

func TestNewServer_NilStorage_Errors(t *testing.T) {
	t.Parallel()
	if _, err := NewServer(nil); err == nil {
		t.Fatal("NewServer(nil) = nil error, want error")
	}
}

func TestNewServer_ValidStorage_OK(t *testing.T) {
	t.Parallel()
	srv, err := NewServer(&fakeStorage{})
	if err != nil {
		t.Fatalf("NewServer = %v, want nil", err)
	}
	if srv == nil {
		t.Fatal("NewServer returned nil server")
	}
	// build must register tools without panicking.
	if got := srv.build(); got == nil {
		t.Fatal("build returned nil mcp server")
	}
}

func TestHandleQueryNodes(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name       string
		in         queryNodesInput
		fakeNodes  []ports.Node
		fakeErr    error
		wantErr    bool
		wantCount  int
		wantQuery  ports.NodeQuery
		checkQuery bool
	}{
		{
			name:    "missing artifact_id rejected",
			in:      queryNodesInput{scope: scope{Branch: "main"}},
			wantErr: true,
		},
		{
			name:    "missing branch rejected",
			in:      queryNodesInput{scope: scope{ArtifactID: "a"}},
			wantErr: true,
		},
		{
			name:      "scoped query maps inputs and results",
			in:        queryNodesInput{scope: scope{ArtifactID: "a", Branch: "main"}, Kind: "code.Block", Limit: 5},
			fakeNodes: []ports.Node{node("n1", "code.Block"), node("n2", "code.Block")},
			wantCount: 2,
			wantQuery: ports.NodeQuery{
				ArtifactRef: core.ArtifactRef{ArtifactID: "a", Branch: "main"},
				Kind:        "code.Block",
				Limit:       5,
			},
			checkQuery: true,
		},
		{
			name:    "storage error propagated",
			in:      queryNodesInput{scope: scope{ArtifactID: "a", Branch: "main"}},
			fakeErr: errors.New("boom"),
			wantErr: true,
		},
	}
	for _, tc := range tests {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			fake := &fakeStorage{queryNodes: tc.fakeNodes, queryErr: tc.fakeErr}
			srv, err := NewServer(fake)
			if err != nil {
				t.Fatalf("NewServer = %v", err)
			}
			_, out, err := srv.handleQueryNodes(context.Background(), nil, tc.in)
			if tc.wantErr {
				if err == nil {
					t.Fatal("want error, got nil")
				}
				return
			}
			if err != nil {
				t.Fatalf("unexpected error: %v", err)
			}
			if len(out.Nodes) != tc.wantCount {
				t.Fatalf("got %d nodes, want %d", len(out.Nodes), tc.wantCount)
			}
			if tc.checkQuery && fake.gotQuery != tc.wantQuery {
				t.Fatalf("storage got query %+v, want %+v", fake.gotQuery, tc.wantQuery)
			}
			if tc.wantCount > 0 && out.Nodes[0].ID != "n1" {
				t.Fatalf("first node id = %q, want n1", out.Nodes[0].ID)
			}
		})
	}
}

func TestHandleReadNode(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name     string
		in       readNodeInput
		fakeNode ports.Node
		fakeErr  error
		wantErr  bool
		wantID   string
	}{
		{
			name:    "missing scope rejected",
			in:      readNodeInput{scope: scope{Branch: "main"}, ID: "n1"},
			wantErr: true,
		},
		{
			name:    "missing id rejected",
			in:      readNodeInput{scope: scope{ArtifactID: "a", Branch: "main"}},
			wantErr: true,
		},
		{
			name:     "scoped read maps result",
			in:       readNodeInput{scope: scope{ArtifactID: "a", Branch: "main"}, ID: "n1"},
			fakeNode: node("n1", "code.Block"),
			wantID:   "n1",
		},
		{
			name:    "not-found surfaced as error",
			in:      readNodeInput{scope: scope{ArtifactID: "a", Branch: "main"}, ID: "missing"},
			fakeErr: ports.ErrArtifactNotFound,
			wantErr: true,
		},
	}
	for _, tc := range tests {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			fake := &fakeStorage{readNode: tc.fakeNode, readErr: tc.fakeErr}
			srv, _ := NewServer(fake)
			_, out, err := srv.handleReadNode(context.Background(), nil, tc.in)
			if tc.wantErr {
				if err == nil {
					t.Fatal("want error, got nil")
				}
				return
			}
			if err != nil {
				t.Fatalf("unexpected error: %v", err)
			}
			if out.Node.ID != tc.wantID {
				t.Fatalf("node id = %q, want %q", out.Node.ID, tc.wantID)
			}
			if fake.gotReadID != tc.in.ID {
				t.Fatalf("storage got id %q, want %q", fake.gotReadID, tc.in.ID)
			}
			wantRef := core.ArtifactRef{ArtifactID: "a", Branch: "main"}
			if fake.gotReadRef != wantRef {
				t.Fatalf("storage got ref %+v, want %+v", fake.gotReadRef, wantRef)
			}
		})
	}
}

func TestHandleReadArtifact(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name     string
		in       readArtifactInput
		fakeMeta ports.ArtifactMeta
		fakeErr  error
		wantErr  bool
		wantURL  string
	}{
		{
			name:    "missing scope rejected",
			in:      readArtifactInput{scope: scope{ArtifactID: "a"}},
			wantErr: true,
		},
		{
			name:     "scoped read maps metadata",
			in:       readArtifactInput{scope: scope{ArtifactID: "a", Branch: "main"}},
			fakeMeta: ports.ArtifactMeta{SourceURL: "https://example.com", ContentHash: "h", Description: "d"},
			wantURL:  "https://example.com",
		},
		{
			name:    "not-found surfaced as error",
			in:      readArtifactInput{scope: scope{ArtifactID: "a", Branch: "main"}},
			fakeErr: ports.ErrArtifactNotFound,
			wantErr: true,
		},
		{
			// Generic (non-ErrArtifactNotFound) storage errors must be wrapped
			// and surfaced via the fallthrough path at tools.go (line ~163).
			name:    "generic storage error wrapped and surfaced",
			in:      readArtifactInput{scope: scope{ArtifactID: "a", Branch: "main"}},
			fakeErr: errors.New("storage: connection reset"),
			wantErr: true,
		},
	}
	for _, tc := range tests {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			fake := &fakeStorage{artifact: tc.fakeMeta, artifactErr: tc.fakeErr}
			srv, _ := NewServer(fake)
			_, out, err := srv.handleReadArtifact(context.Background(), nil, tc.in)
			if tc.wantErr {
				if err == nil {
					t.Fatal("want error, got nil")
				}
				return
			}
			if err != nil {
				t.Fatalf("unexpected error: %v", err)
			}
			if out.SourceURL != tc.wantURL {
				t.Fatalf("source_url = %q, want %q", out.SourceURL, tc.wantURL)
			}
			wantRef := core.ArtifactRef{ArtifactID: "a", Branch: "main"}
			if fake.gotArtifactRef != wantRef {
				t.Fatalf("storage got ref %+v, want %+v", fake.gotArtifactRef, wantRef)
			}
		})
	}
}

func TestScopeValidate(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name    string
		s       scope
		wantErr bool
	}{
		{"both set", scope{ArtifactID: "a", Branch: "b"}, false},
		{"empty artifact", scope{Branch: "b"}, true},
		{"empty branch", scope{ArtifactID: "a"}, true},
		{"both empty", scope{}, true},
	}
	for _, tc := range tests {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			err := tc.s.validate()
			if (err != nil) != tc.wantErr {
				t.Fatalf("validate() err = %v, wantErr %v", err, tc.wantErr)
			}
		})
	}
}
