package ingest

import (
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strconv"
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

	// queryResult is the slice QueryNodes pages through. The runner paginates
	// in pages of 100 via the integer-offset cursor; the fake honors the
	// cursor + limit so a multi-page exhaustion path is exercised faithfully.
	queryResult []ports.Node
	queryErr    error

	// deleteByPathErr is returned by DeleteNodesByFilePath. deleteByPathCalls
	// records each non-empty invocation's path set for assertions.
	deleteByPathErr   error
	deleteByPathCalls [][]string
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

// QueryNodes pages through queryResult honoring the integer-offset cursor and
// limit, mirroring the dgraph adapter's pagination so the runner's
// cursor-exhaustion loop is exercised end-to-end. An empty cursor parses to
// offset 0.
func (s *fakeStorage) QueryNodes(_ context.Context, q ports.NodeQuery) ([]ports.Node, error) {
	if s.queryErr != nil {
		return nil, s.queryErr
	}
	offset := 0
	if q.Cursor != "" {
		o, err := strconv.Atoi(q.Cursor)
		if err != nil {
			return nil, err
		}
		offset = o
	}
	if offset >= len(s.queryResult) {
		return nil, nil
	}
	end := offset + q.Limit
	if q.Limit <= 0 || end > len(s.queryResult) {
		end = len(s.queryResult)
	}
	page := make([]ports.Node, end-offset)
	copy(page, s.queryResult[offset:end])
	return page, nil
}

// DeleteNodesByFilePath records the non-empty path set and returns the
// configured error. Empty sets are a no-op (not recorded), matching the port
// contract the runner relies on.
func (s *fakeStorage) DeleteNodesByFilePath(_ context.Context, _ core.ArtifactRef, filePaths []string) error {
	if len(filePaths) == 0 {
		return nil
	}
	if s.deleteByPathErr != nil {
		return s.deleteByPathErr
	}
	cp := make([]string, len(filePaths))
	copy(cp, filePaths)
	s.deleteByPathCalls = append(s.deleteByPathCalls, cp)
	return nil
}
func (s *fakeStorage) QueryEdges(context.Context, ports.EdgeQuery) ([]ports.Edge, error) {
	return nil, nil
}
func (s *fakeStorage) ListArtifacts(_ context.Context) ([]core.ArtifactRef, error) {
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

// storedFileNode builds a minimal current code.File node carrying filePath +
// rawHash, the shape storedFileHashes reads to build its hash map.
func storedFileNode(ref core.ArtifactRef, filePath, rawHash string) ports.Node {
	return ports.Node{
		Core: ports.NodeCore{
			ID:          "file:" + filePath,
			ArtifactRef: ref,
			Version:     core.Version{Start: 1, End: core.OpenVersionEnd},
			Kind:        "code.File",
			Position:    &core.Position{},
			FilePath:    filePath,
			FileRawHash: rawHash,
		},
		CodeExt: &ports.CodeNodeExt{LanguageID: "go"},
	}
}

func TestRunner_Ingest_UnchangedFile_SkippedNotReparsed(t *testing.T) {
	root := writeRepo(t)
	goFile := filepath.Join(root, "foo", "foo.go")

	pf := parsedGoFile()
	pf.Path = goFile
	parser := &fakeParser{byPath: map[string]ports.ParsedFile{goFile: pf}}

	storage := newFakeStorage()
	// Seed the stored graph with this file's nodes hashed at the CURRENT on-disk
	// content, so the runner classifies it as unchanged.
	rawHash := core.RawFileHash([]byte(goSrc))
	storage.queryResult = []ports.Node{storedFileNode(
		core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"},
		goFile, rawHash,
	)}

	r := NewRunner(parser, storage)
	ref := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}
	if err := r.Ingest(context.Background(), root, ref, 2); err != nil {
		t.Fatalf("Ingest: %v", err)
	}

	if len(parser.calls) != 0 {
		t.Errorf("unchanged file must NOT be re-parsed; ParseFiles called %d times", len(parser.calls))
	}
	if storage.writeNodes != 0 {
		t.Errorf("unchanged file must NOT be re-written; WriteNodes called %d times", storage.writeNodes)
	}
	if len(storage.deleteByPathCalls) != 0 {
		t.Errorf("unchanged file must NOT be evicted; DeleteNodesByFilePath called %d times", len(storage.deleteByPathCalls))
	}
}

func TestRunner_Ingest_ChangedFile_EvictedAndReparsed(t *testing.T) {
	root := writeRepo(t)
	goFile := filepath.Join(root, "foo", "foo.go")

	pf := parsedGoFile()
	pf.Path = goFile
	parser := &fakeParser{byPath: map[string]ports.ParsedFile{goFile: pf}}

	storage := newFakeStorage()
	// Seed a STALE hash so the on-disk content differs → file is "changed".
	storage.queryResult = []ports.Node{storedFileNode(
		core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"},
		goFile, "stalehash00000000",
	)}

	r := NewRunner(parser, storage)
	ref := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}
	if err := r.Ingest(context.Background(), root, ref, 2); err != nil {
		t.Fatalf("Ingest: %v", err)
	}

	if len(parser.calls) != 1 {
		t.Fatalf("changed file must be re-parsed once; ParseFiles called %d times", len(parser.calls))
	}
	if storage.writeNodes != 1 {
		t.Errorf("changed file must be re-written; WriteNodes called %d times, want 1", storage.writeNodes)
	}
	if len(storage.deleteByPathCalls) != 1 {
		t.Fatalf("changed file must be evicted once; DeleteNodesByFilePath called %d times", len(storage.deleteByPathCalls))
	}
	if got := storage.deleteByPathCalls[0]; len(got) != 1 || got[0] != goFile {
		t.Errorf("eviction set: got %v, want [%s]", got, goFile)
	}
}

func TestRunner_Ingest_RemovedFile_EvictedNotReparsed(t *testing.T) {
	root := writeRepo(t)
	goFile := filepath.Join(root, "foo", "foo.go")
	removedPath := filepath.Join(root, "gone", "gone.go") // stored but absent from walk

	pf := parsedGoFile()
	pf.Path = goFile
	parser := &fakeParser{byPath: map[string]ports.ParsedFile{goFile: pf}}

	storage := newFakeStorage()
	ref := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}
	// foo.go stored at current hash (unchanged); gone.go stored but no longer on disk.
	storage.queryResult = []ports.Node{
		storedFileNode(ref, goFile, core.RawFileHash([]byte(goSrc))),
		storedFileNode(ref, removedPath, "anyhash000000000"),
	}

	r := NewRunner(parser, storage)
	if err := r.Ingest(context.Background(), root, ref, 2); err != nil {
		t.Fatalf("Ingest: %v", err)
	}

	if len(parser.calls) != 0 {
		t.Errorf("removed file must not trigger a re-parse (foo.go unchanged); ParseFiles called %d times", len(parser.calls))
	}
	if len(storage.deleteByPathCalls) != 1 {
		t.Fatalf("removed file must be evicted once; DeleteNodesByFilePath called %d times", len(storage.deleteByPathCalls))
	}
	got := storage.deleteByPathCalls[0]
	if len(got) != 1 || got[0] != removedPath {
		t.Errorf("eviction set: got %v, want [%s]", got, removedPath)
	}
}

func TestRunner_Ingest_FirstIngest_EmptyStore_WritesAll(t *testing.T) {
	root := writeRepo(t)
	goFile := filepath.Join(root, "foo", "foo.go")

	pf := parsedGoFile()
	pf.Path = goFile
	parser := &fakeParser{byPath: map[string]ports.ParsedFile{goFile: pf}}

	storage := newFakeStorage() // queryResult nil → empty stored map → all changed
	r := NewRunner(parser, storage)
	ref := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}
	if err := r.Ingest(context.Background(), root, ref, 1); err != nil {
		t.Fatalf("Ingest: %v", err)
	}

	if len(parser.calls) != 1 {
		t.Fatalf("first ingest must parse all files; ParseFiles called %d times", len(parser.calls))
	}
	if storage.writeNodes != 1 || len(storage.nodes) != 4 {
		t.Errorf("first ingest must write all nodes; writeNodes=%d nodes=%d, want 1/4", storage.writeNodes, len(storage.nodes))
	}
	// On first ingest every walked file is "changed", so the pre-write eviction
	// fires for those paths (a harmless no-op against an empty store at the
	// adapter — but the call is correct: evict-before-write). It must target
	// exactly the walked file, never a stale/removed path (none stored).
	if len(storage.deleteByPathCalls) != 1 {
		t.Fatalf("first ingest evicts changed files before write; DeleteNodesByFilePath called %d times, want 1", len(storage.deleteByPathCalls))
	}
	if got := storage.deleteByPathCalls[0]; len(got) != 1 || got[0] != goFile {
		t.Errorf("first-ingest eviction set: got %v, want [%s]", got, goFile)
	}
}

func TestRunner_Ingest_QueryError_Propagates(t *testing.T) {
	root := writeRepo(t)
	parser := &fakeParser{byPath: map[string]ports.ParsedFile{}}
	storage := newFakeStorage()
	sentinel := errors.New("query boom")
	storage.queryErr = sentinel
	r := NewRunner(parser, storage)

	ref := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}
	err := r.Ingest(context.Background(), root, ref, 1)
	if !errors.Is(err, sentinel) {
		t.Fatalf("error should wrap query error; got %v", err)
	}
}

func TestRunner_Ingest_DeleteError_Propagates(t *testing.T) {
	root := writeRepo(t)
	goFile := filepath.Join(root, "foo", "foo.go")
	pf := parsedGoFile()
	pf.Path = goFile
	parser := &fakeParser{byPath: map[string]ports.ParsedFile{goFile: pf}}

	storage := newFakeStorage()
	ref := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}
	storage.queryResult = []ports.Node{storedFileNode(ref, goFile, "stalehash00000000")}
	sentinel := errors.New("delete boom")
	storage.deleteByPathErr = sentinel
	r := NewRunner(parser, storage)

	err := r.Ingest(context.Background(), root, ref, 2)
	if !errors.Is(err, sentinel) {
		t.Fatalf("error should wrap delete error; got %v", err)
	}
}

// TestRunner_Ingest_StoredFileHashes_MultiPageExhaustion seeds 101 current
// file nodes into the fake storage — more than the 100-row page size used by
// storedFileHashes — and verifies the runner paginates to exhaustion, classifying
// all 101 files as unchanged (0 parse calls, 0 writes, 0 evictions). This
// exercises the cursor loop in storedFileHashes, which a single-page QueryNodes
// call would miss.
func TestRunner_Ingest_StoredFileHashes_MultiPageExhaustion(t *testing.T) {
	const count = 101
	root := t.TempDir()

	ref := core.ArtifactRef{ArtifactID: "github.com/example/big", Branch: "main"}
	storage := newFakeStorage()

	// Create count distinct .go files under root and build matching stored nodes.
	storedNodes := make([]ports.Node, 0, count)
	for i := range count {
		// Each file has unique content so its RawFileHash is distinct.
		content := fmt.Sprintf("package p%d\n", i)
		path := filepath.Join(root, fmt.Sprintf("f%03d", i), fmt.Sprintf("f%03d.go", i))
		mustWrite(t, path, content)
		storedNodes = append(storedNodes, storedFileNode(ref, path, core.RawFileHash([]byte(content))))
	}
	storage.queryResult = storedNodes

	// Parser must not be called — all files are unchanged.
	parser := &fakeParser{byPath: map[string]ports.ParsedFile{}}
	r := NewRunner(parser, storage)

	if err := r.Ingest(context.Background(), root, ref, 2); err != nil {
		t.Fatalf("Ingest: %v", err)
	}
	if len(parser.calls) != 0 {
		t.Errorf("unchanged files must not trigger ParseFiles; called %d times", len(parser.calls))
	}
	if storage.writeNodes != 0 {
		t.Errorf("unchanged files must not trigger WriteNodes; called %d times", storage.writeNodes)
	}
	if len(storage.deleteByPathCalls) != 0 {
		t.Errorf("unchanged files must not trigger eviction; DeleteNodesByFilePath called %d times", len(storage.deleteByPathCalls))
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
