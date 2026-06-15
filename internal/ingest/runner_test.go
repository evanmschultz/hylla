package ingest

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// fakeParser is an in-memory ports.ParserPort. It returns a pre-seeded
// ParsedFile per requested path (keyed by path), or a configured error. This is
// a thin pass-through seam, so a fake is appropriate per the project test rules.
type fakeParser struct {
	byPath map[string]ports.ParsedFile
	err    error
	calls  [][]string
}

func (f *fakeParser) ParseFiles(_ context.Context, paths []string) ([]ports.ParsedFile, error) {
	f.calls = append(f.calls, paths)
	if f.err != nil {
		return nil, f.err
	}
	out := make([]ports.ParsedFile, 0, len(paths))
	for _, p := range paths {
		pf, ok := f.byPath[p]
		if !ok {
			pf = ports.ParsedFile{Path: p}
		}
		out = append(out, pf)
	}
	return out, nil
}

// fakeStorage is an in-memory ports.StoragePort capturing the calls the runner
// makes. Only the four methods the runner uses are meaningfully implemented; the
// rest satisfy the interface with minimal stubs. Validation is run on every
// node/edge to mirror the real adapter's fail-loud contract.
type fakeStorage struct {
	upserted   map[string]ports.ArtifactMeta
	nodes      []ports.Node
	edges      []ports.Edge
	upsertErr  error
	nodesErr   error
	edgesErr   error
	upsertCnt  int
	writeNodes int
	writeEdges int
}

func newFakeStorage() *fakeStorage {
	return &fakeStorage{upserted: map[string]ports.ArtifactMeta{}}
}

func (s *fakeStorage) UpsertArtifact(_ context.Context, ref core.ArtifactRef, meta ports.ArtifactMeta) error {
	s.upsertCnt++
	if s.upsertErr != nil {
		return s.upsertErr
	}
	s.upserted[ref.String()] = meta
	return nil
}

func (s *fakeStorage) WriteNodes(_ context.Context, nodes []ports.Node) error {
	s.writeNodes++
	if s.nodesErr != nil {
		return s.nodesErr
	}
	for i := range nodes {
		if err := nodes[i].Core.Validate(&nodes[i]); err != nil {
			return err
		}
	}
	s.nodes = append(s.nodes, nodes...)
	return nil
}

func (s *fakeStorage) WriteEdges(_ context.Context, edges []ports.Edge) error {
	s.writeEdges++
	if s.edgesErr != nil {
		return s.edgesErr
	}
	for i := range edges {
		if err := edges[i].Validate(); err != nil {
			return err
		}
	}
	s.edges = append(s.edges, edges...)
	return nil
}

// Unused-by-runner StoragePort methods — minimal stubs to satisfy the interface.
func (s *fakeStorage) DeleteArtifact(context.Context, core.ArtifactRef) error { return nil }
func (s *fakeStorage) WriteNode(context.Context, ports.Node) error            { return nil }
func (s *fakeStorage) WriteEdge(context.Context, ports.Edge) error            { return nil }
func (s *fakeStorage) ReadNode(context.Context, core.ArtifactRef, string) (ports.Node, error) {
	return ports.Node{}, ports.ErrArtifactNotFound
}
func (s *fakeStorage) ReadArtifact(context.Context, core.ArtifactRef) (ports.ArtifactMeta, error) {
	return ports.ArtifactMeta{}, ports.ErrArtifactNotFound
}
func (s *fakeStorage) QueryNodes(context.Context, ports.NodeQuery) ([]ports.Node, error) {
	return nil, nil
}
func (s *fakeStorage) QueryEdges(context.Context, ports.EdgeQuery) ([]ports.Edge, error) {
	return nil, nil
}
func (s *fakeStorage) Close() error { return nil }

// writeRepo lays down a tiny repo under a temp dir: a .go file, a skipped
// vendored file, and a non-source file. Returns the root.
func writeRepo(t *testing.T) string {
	t.Helper()
	root := t.TempDir()
	mustWrite(t, filepath.Join(root, "foo", "foo.go"), goSrc)
	mustWrite(t, filepath.Join(root, "vendor", "dep", "dep.go"), "package dep\n")
	mustWrite(t, filepath.Join(root, ".git", "config"), "ignored\n")
	mustWrite(t, filepath.Join(root, "README.txt"), "not source\n")
	return root
}

func mustWrite(t *testing.T, path, content string) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatalf("mkdir: %v", err)
	}
	if err := os.WriteFile(path, []byte(content), 0o644); err != nil {
		t.Fatalf("write %q: %v", path, err)
	}
}

func TestRunner_Ingest_WritesNodesAndEdges(t *testing.T) {
	root := writeRepo(t)
	goFile := filepath.Join(root, "foo", "foo.go")

	pf := parsedGoFile()
	pf.Path = goFile // align fake parser output with the real walked path
	parser := &fakeParser{byPath: map[string]ports.ParsedFile{goFile: pf}}
	storage := newFakeStorage()
	r := NewRunner(parser, storage)

	ref := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}
	if err := r.Ingest(context.Background(), root, ref, 1); err != nil {
		t.Fatalf("Ingest: %v", err)
	}

	if storage.upsertCnt != 1 {
		t.Errorf("UpsertArtifact called %d times, want 1", storage.upsertCnt)
	}
	// 1 file node + 3 decl nodes.
	if len(storage.nodes) != 4 {
		t.Errorf("nodes written: got %d, want 4", len(storage.nodes))
	}
	if len(storage.edges) != 3 {
		t.Errorf("edges written: got %d, want 3", len(storage.edges))
	}
	// Nodes must be written before edges (storage.writeNodes call must precede).
	if storage.writeNodes != 1 || storage.writeEdges != 1 {
		t.Errorf("write call counts: nodes=%d edges=%d, want 1/1", storage.writeNodes, storage.writeEdges)
	}
}

func TestRunner_Ingest_OnlyWalksSourceFiles(t *testing.T) {
	root := writeRepo(t)
	parser := &fakeParser{byPath: map[string]ports.ParsedFile{}}
	storage := newFakeStorage()
	r := NewRunner(parser, storage)

	ref := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}
	if err := r.Ingest(context.Background(), root, ref, 1); err != nil {
		t.Fatalf("Ingest: %v", err)
	}

	// Exactly one path should have been handed to ParseFiles: foo/foo.go.
	// vendor/, .git/, and README.txt must be excluded.
	if len(parser.calls) != 1 {
		t.Fatalf("ParseFiles called %d times, want 1", len(parser.calls))
	}
	if got := len(parser.calls[0]); got != 1 {
		t.Fatalf("parsed file count: got %d, want 1 (vendor/.git/.txt excluded)", got)
	}
	if filepath.Base(parser.calls[0][0]) != "foo.go" {
		t.Fatalf("parsed wrong file: %q", parser.calls[0][0])
	}
}

func TestRunner_Ingest_EmptyRepo_UpsertsButWritesNothing(t *testing.T) {
	root := t.TempDir() // no source files
	parser := &fakeParser{}
	storage := newFakeStorage()
	r := NewRunner(parser, storage)

	ref := core.ArtifactRef{ArtifactID: "github.com/example/empty", Branch: "main"}
	if err := r.Ingest(context.Background(), root, ref, 1); err != nil {
		t.Fatalf("Ingest empty: %v", err)
	}
	if storage.upsertCnt != 1 {
		t.Errorf("empty repo should still upsert artifact; got %d", storage.upsertCnt)
	}
	if len(parser.calls) != 0 {
		t.Errorf("empty repo should not call ParseFiles; got %d", len(parser.calls))
	}
	if len(storage.nodes) != 0 {
		t.Errorf("empty repo should write no nodes; got %d", len(storage.nodes))
	}
}

func TestRunner_Ingest_ParseError_Propagates(t *testing.T) {
	root := writeRepo(t)
	sentinel := errors.New("boom")
	parser := &fakeParser{err: sentinel}
	storage := newFakeStorage()
	r := NewRunner(parser, storage)

	ref := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}
	err := r.Ingest(context.Background(), root, ref, 1)
	if err == nil {
		t.Fatalf("expected error on parse failure, got nil")
	}
	if !errors.Is(err, sentinel) {
		t.Fatalf("error should wrap parser error; got %v", err)
	}
}

func TestRunner_Ingest_StorageWriteError_Propagates(t *testing.T) {
	root := writeRepo(t)
	goFile := filepath.Join(root, "foo", "foo.go")
	pf := parsedGoFile()
	pf.Path = goFile
	parser := &fakeParser{byPath: map[string]ports.ParsedFile{goFile: pf}}
	sentinel := errors.New("write fail")
	storage := newFakeStorage()
	storage.nodesErr = sentinel
	r := NewRunner(parser, storage)

	ref := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}
	err := r.Ingest(context.Background(), root, ref, 1)
	if !errors.Is(err, sentinel) {
		t.Fatalf("error should wrap storage error; got %v", err)
	}
}

func TestRunner_Ingest_EmptyArtifactID_Rejected(t *testing.T) {
	r := NewRunner(&fakeParser{}, newFakeStorage())
	err := r.Ingest(context.Background(), t.TempDir(), core.ArtifactRef{Branch: "main"}, 1)
	if err == nil {
		t.Fatalf("expected error for empty ArtifactID")
	}
}

func TestNewRunner_NilPorts_Panic(t *testing.T) {
	t.Run("nil parser", func(t *testing.T) {
		defer func() {
			if recover() == nil {
				t.Fatalf("expected panic on nil parser")
			}
		}()
		NewRunner(nil, newFakeStorage())
	})
	t.Run("nil storage", func(t *testing.T) {
		defer func() {
			if recover() == nil {
				t.Fatalf("expected panic on nil storage")
			}
		}()
		NewRunner(&fakeParser{}, nil)
	})
}
