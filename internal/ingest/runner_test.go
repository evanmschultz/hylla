package ingest

import (
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// fakeParser is an in-memory ports.ParserPort. It returns the preset files
// slice unconditionally (recording the call for path-list assertions) or a
// configured error. This is a thin pass-through seam, so a fake is
// appropriate per the project test rules.
//
// Preferred usage: set files to the exact []ports.ParsedFile the test needs;
// construct a fresh instance per scenario.
//
// Compatibility: byPath is a legacy map accepted only by doc_builder_test.go
// (which is outside the de-fake scope). When files is non-nil it takes
// precedence; otherwise ParseFiles iterates byPath WITHOUT any synthesis
// fallback — missing keys produce no output, never a synthesised default.
// New tests MUST use files, not byPath.
type fakeParser struct {
	files  []ports.ParsedFile
	byPath map[string]ports.ParsedFile // legacy; new tests use files
	err    error
	calls  [][]string
}

func (f *fakeParser) ParseFiles(_ context.Context, paths []string) ([]ports.ParsedFile, error) {
	f.calls = append(f.calls, paths)
	if f.err != nil {
		return nil, f.err
	}
	// Preferred path: return the preset slice unconditionally.
	if f.files != nil {
		return f.files, nil
	}
	// Legacy path: map lookup without synthesis — missing keys are silently
	// omitted; no default ParsedFile is ever constructed from the path.
	if f.byPath != nil {
		out := make([]ports.ParsedFile, 0, len(paths))
		for _, p := range paths {
			if pf, ok := f.byPath[p]; ok {
				out = append(out, pf)
			}
		}
		return out, nil
	}
	return nil, nil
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

	// queryPages is a recorded sequence of preset responses for QueryNodes.
	// Each successive call advances queryIdx and hands out the next page.
	// An index past the end returns nil, nil (empty — signals cursor exhaustion).
	queryPages [][]ports.Node
	queryIdx   int
	queryErr   error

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

// QueryNodes returns the next preset page from the recorded queryPages sequence,
// advancing queryIdx on each call. When all pages are exhausted it returns nil,
// nil — signalling cursor exhaustion to the runner's pagination loop. No cursor
// arithmetic or offset computation is performed.
func (s *fakeStorage) QueryNodes(_ context.Context, _ ports.NodeQuery) ([]ports.Node, error) {
	if s.queryErr != nil {
		return nil, s.queryErr
	}
	if s.queryIdx >= len(s.queryPages) {
		return nil, nil
	}
	page := s.queryPages[s.queryIdx]
	s.queryIdx++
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

	// No stored nodes — empty store means the file is "changed" and must be
	// parsed + written.
	parser := &fakeParser{files: []ports.ParsedFile{pf}}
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
	// Parser returns nothing — this test only cares about WHICH paths were passed.
	parser := &fakeParser{}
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
	parser := &fakeParser{files: []ports.ParsedFile{pf}}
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

	// parser.files is intentionally empty — parser must NOT be called.
	parser := &fakeParser{}

	storage := newFakeStorage()
	// Seed the stored graph with this file's nodes hashed at the CURRENT on-disk
	// content, so the runner classifies it as unchanged. A single short page
	// (1 < 100) signals cursor exhaustion.
	rawHash := core.RawFileHash([]byte(goSrc))
	storage.queryPages = [][]ports.Node{{
		storedFileNode(
			core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"},
			goFile, rawHash,
		),
	}}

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
	parser := &fakeParser{files: []ports.ParsedFile{pf}}

	storage := newFakeStorage()
	// Seed a STALE hash so the on-disk content differs → file is "changed".
	// A single short page (1 < 100) signals cursor exhaustion.
	storage.queryPages = [][]ports.Node{{
		storedFileNode(
			core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"},
			goFile, "stalehash00000000",
		),
	}}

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

	// parser.files is intentionally empty — foo.go is unchanged, gone.go is
	// only evicted (not re-parsed).
	parser := &fakeParser{}

	storage := newFakeStorage()
	ref := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}
	// foo.go stored at current hash (unchanged); gone.go stored but no longer on
	// disk. A single short page (2 < 100) signals cursor exhaustion.
	storage.queryPages = [][]ports.Node{{
		storedFileNode(ref, goFile, core.RawFileHash([]byte(goSrc))),
		storedFileNode(ref, removedPath, "anyhash000000000"),
	}}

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
	parser := &fakeParser{files: []ports.ParsedFile{pf}}

	storage := newFakeStorage() // queryPages nil → empty stored map → all changed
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
	parser := &fakeParser{}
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
	parser := &fakeParser{files: []ports.ParsedFile{pf}}

	storage := newFakeStorage()
	ref := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}
	// Stale hash → file is "changed" → eviction fires → deleteByPathErr is returned.
	storage.queryPages = [][]ports.Node{{
		storedFileNode(ref, goFile, "stalehash00000000"),
	}}
	sentinel := errors.New("delete boom")
	storage.deleteByPathErr = sentinel
	r := NewRunner(parser, storage)

	err := r.Ingest(context.Background(), root, ref, 2)
	if !errors.Is(err, sentinel) {
		t.Fatalf("error should wrap delete error; got %v", err)
	}
}

// TestRunner_Ingest_StoredFileHashes_MultiPageExhaustion seeds 101 current
// file nodes as two preset pages (100 + 1) — more than the 100-row page size
// used by storedFileHashes — and verifies the runner paginates to exhaustion,
// classifying all 101 files as unchanged (0 parse calls, 0 writes, 0 evictions).
// This exercises the cursor loop in storedFileHashes, which a single-page
// QueryNodes call would miss.
func TestRunner_Ingest_StoredFileHashes_MultiPageExhaustion(t *testing.T) {
	const count = 101
	root := t.TempDir()

	ref := core.ArtifactRef{ArtifactID: "github.com/example/big", Branch: "main"}
	storage := newFakeStorage()

	// Create count distinct .go files under root and build matching stored nodes.
	allNodes := make([]ports.Node, 0, count)
	for i := range count {
		// Each file has unique content so its RawFileHash is distinct.
		content := fmt.Sprintf("package p%d\n", i)
		path := filepath.Join(root, fmt.Sprintf("f%03d", i), fmt.Sprintf("f%03d.go", i))
		mustWrite(t, path, content)
		allNodes = append(allNodes, storedFileNode(ref, path, core.RawFileHash([]byte(content))))
	}

	// Split into two preset pages: first 100 (full page → runner continues) then
	// remaining 1 (short page → runner stops). The fake hands these out in order
	// without any cursor/offset arithmetic.
	storage.queryPages = [][]ports.Node{
		allNodes[:100], // full page — runner sees len == pageSize, iterates
		allNodes[100:], // short page — runner sees len < pageSize, stops
	}

	// Parser must not be called — all files are unchanged.
	parser := &fakeParser{}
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

// fakeDocLoader is a real-data-provider DocLoaderPort: it returns a pre-seeded
// ports.DocLoadResult per path, recording each call. It is a data provider (a
// canned value DTO), not a behavioral mock — appropriate here per the project
// test rules for exercising the runner's loader-routing seam without a live
// pdfium WASM pool.
type fakeDocLoader struct {
	byPath map[string]ports.DocLoadResult
	calls  []string
}

func (f *fakeDocLoader) Load(_ context.Context, path string, _ []byte) (ports.DocLoadResult, error) {
	f.calls = append(f.calls, path)
	return f.byPath[path], nil
}

// TestRunner_Ingest_RoutesPdfThroughDocLoader verifies the THIRD routing branch:
// a .pdf file is collected by the walker and routed to the DocLoader path (not
// the code path), producing one doc.Doc node carrying the raw blob ref plus one
// doc.Page node per page carrying its PageImage / PageIndex, while a sibling .go
// file still flows through the code path.
func TestRunner_Ingest_RoutesPdfThroughDocLoader(t *testing.T) {
	root := t.TempDir()
	pdfFile := filepath.Join(root, "docs", "manual.pdf")
	goFile := filepath.Join(root, "foo", "foo.go")
	mustWrite(t, pdfFile, "%PDF-1.4 fake bytes")
	mustWrite(t, goFile, goSrc)

	pf := parsedGoFile()
	pf.Path = goFile
	parser := &fakeParser{files: []ports.ParsedFile{pf}}

	const (
		rawHex  = "1111111111111111111111111111111111111111111111111111111111111111"
		imgHex  = "2222222222222222222222222222222222222222222222222222222222222222"
		img1Hex = "4444444444444444444444444444444444444444444444444444444444444444"
	)
	dl := &fakeDocLoader{byPath: map[string]ports.DocLoadResult{
		pdfFile: {
			Raw: ports.BlobRef{Hash: rawHex, ContentType: "application/pdf", ByteLen: 19},
			Pages: []ports.DocPage{
				{Index: 0, Text: "page zero", Image: ports.BlobRef{Hash: imgHex, ContentType: "image/png", ByteLen: 100}},
				{Index: 1, Text: "page one", Image: ports.BlobRef{Hash: img1Hex, ContentType: "image/png", ByteLen: 200}},
			},
		},
	}}
	storage := newFakeStorage()
	r := NewRunner(parser, storage, WithDocLoader(dl))

	ref := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}
	if err := r.Ingest(context.Background(), root, ref, 1); err != nil {
		t.Fatalf("Ingest: %v", err)
	}

	// The loader must have seen exactly the PDF.
	if len(dl.calls) != 1 || dl.calls[0] != pdfFile {
		t.Fatalf("doc loader calls: got %v, want [%s]", dl.calls, pdfFile)
	}
	// The PDF must NOT have leaked into the code parser's batch.
	if len(parser.calls) != 1 {
		t.Fatalf("code parser call batches: got %d, want 1", len(parser.calls))
	}
	for _, p := range parser.calls[0] {
		if isLoaderPath(p) {
			t.Fatalf("pdf %q leaked into the code path", p)
		}
	}

	var docDoc, docPage, codeNodes int
	for _, n := range storage.nodes {
		switch {
		case n.Core.Kind == "doc.Doc":
			docDoc++
			if n.Core.RawBlob == nil || n.Core.RawBlob.Hash != rawHex {
				t.Errorf("doc.Doc node missing raw blob ref; got %+v", n.Core.RawBlob)
			}
		case n.Core.Kind == "doc.Page":
			docPage++
			if n.DocExt == nil || n.DocExt.PageImage == nil {
				t.Errorf("doc.Page node %q missing PageImage", n.Core.ID)
			}
		case len(n.Core.Kind) >= 5 && n.Core.Kind[:5] == "code.":
			codeNodes++
		}
	}
	if docDoc != 1 {
		t.Errorf("doc.Doc nodes: got %d, want 1", docDoc)
	}
	if docPage != 2 {
		t.Errorf("doc.Page nodes: got %d, want 2", docPage)
	}
	if codeNodes == 0 {
		t.Errorf("expected code nodes from the .go file, got 0")
	}
}

// TestRunner_Ingest_NoDocLoader_PdfSkipped verifies the additive invariant: a
// Runner constructed WITHOUT WithDocLoader silently DROPS .pdf files — they are
// not forwarded to the code parser (binary bytes would cause a spurious parse
// error) and produce no nodes. The sibling .go file still flows through the code
// path and produces its expected nodes.
func TestRunner_Ingest_NoDocLoader_PdfSkipped(t *testing.T) {
	root := t.TempDir()
	pdfFile := filepath.Join(root, "docs", "manual.pdf")
	goFile := filepath.Join(root, "foo", "foo.go")
	mustWrite(t, pdfFile, "%PDF-1.4 fake bytes")
	mustWrite(t, goFile, goSrc)

	pf := parsedGoFile()
	pf.Path = goFile
	parser := &fakeParser{files: []ports.ParsedFile{pf}}
	storage := newFakeStorage()
	r := NewRunner(parser, storage) // no WithDocLoader

	ref := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}
	if err := r.Ingest(context.Background(), root, ref, 1); err != nil {
		t.Fatalf("Ingest: %v", err)
	}

	// No doc-load nodes must be produced.
	for _, n := range storage.nodes {
		if n.Core.Kind == "doc.Doc" || n.Core.Kind == "doc.Page" {
			t.Fatalf("no-loader runner must not produce doc-load nodes; got %q", n.Core.Kind)
		}
	}
	// The code parser must be called exactly once, for foo.go only.
	if len(parser.calls) != 1 {
		t.Fatalf("code parser call batches: got %d, want 1", len(parser.calls))
	}
	// The .pdf must NOT appear in the code parser's file list.
	for _, p := range parser.calls[0] {
		if isLoaderPath(p) {
			t.Fatalf("no-loader runner must not forward .pdf %q to the code parser", p)
		}
	}
	// Exactly the .go file was parsed.
	if len(parser.calls[0]) != 1 || filepath.Base(parser.calls[0][0]) != "foo.go" {
		t.Errorf("code parser file list: got %v, want [foo.go]", parser.calls[0])
	}
}

// TestRunner_Ingest_NoDocLoader_PdfChangedNoNodes verifies that a changed .pdf
// file with NO DocLoader wired produces zero nodes and does NOT reach the code
// parser. This is the FIX 1 regression case: the walker collects .pdf files
// unconditionally; without a loader, Ingest must drop them silently.
func TestRunner_Ingest_NoDocLoader_PdfChangedNoNodes(t *testing.T) {
	root := t.TempDir()
	pdfFile := filepath.Join(root, "docs", "spec.pdf")
	mustWrite(t, pdfFile, "%PDF-1.4 binary content")

	parser := &fakeParser{} // no parse result for pdf
	storage := newFakeStorage()
	r := NewRunner(parser, storage) // no WithDocLoader

	ref := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}
	if err := r.Ingest(context.Background(), root, ref, 1); err != nil {
		t.Fatalf("Ingest with pdf only, no loader: %v", err)
	}

	// No nodes must be written — the .pdf is dropped before reaching the code parser.
	if len(storage.nodes) != 0 {
		t.Errorf("node count: got %d, want 0 (.pdf without docLoader must produce no nodes)", len(storage.nodes))
	}
	// The code parser must never be called — no code files in the walk.
	if len(parser.calls) != 0 {
		t.Errorf("ParseFiles call count: got %d, want 0 (.pdf must not reach code parser)", len(parser.calls))
	}
}

// TestRunner_Ingest_DepManifestFiles_ProduceDepNodes verifies the dep route:
// a repo containing go.mod + go.sum produces dep.Module nodes on the "manifest"
// and "lock" surfaces respectively. This is the production-gap regression test
// that caught BuildDeps never being called (walker skipped go.mod/go.sum and
// runner had no dep route).
func TestRunner_Ingest_DepManifestFiles_ProduceDepNodes(t *testing.T) {
	root := t.TempDir()

	const modContent = `module github.com/example/test-dep

go 1.21

require (
	github.com/example/alpha v1.2.3
	github.com/example/beta v0.5.0
)
`
	const sumContent = `github.com/example/alpha v1.2.3 h1:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa=
github.com/example/alpha v1.2.3/go.mod h1:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb=
github.com/example/beta v0.5.0 h1:cccccccccccccccccccccccccccccccccccccccccc=
github.com/example/beta v0.5.0/go.mod h1:dddddddddddddddddddddddddddddddddddddddddd=
`
	mustWrite(t, filepath.Join(root, "go.mod"), modContent)
	mustWrite(t, filepath.Join(root, "go.sum"), sumContent)

	// No Go source files — the dep route must work independently.
	parser := &fakeParser{}
	storage := newFakeStorage()
	r := NewRunner(parser, storage)

	ref := core.ArtifactRef{ArtifactID: "github.com/example/test-dep", Branch: "main"}
	if err := r.Ingest(context.Background(), root, ref, 1); err != nil {
		t.Fatalf("Ingest: %v", err)
	}

	if len(storage.nodes) == 0 {
		t.Fatalf("expected dep.Module nodes from go.mod/go.sum; got 0")
	}

	var manifestCount, lockCount int
	for _, n := range storage.nodes {
		if n.Core.Kind != "dep.Module" {
			t.Errorf("unexpected node kind %q; want dep.Module", n.Core.Kind)
		}
		if n.DepExt == nil {
			t.Errorf("dep.Module node %q has nil DepExt", n.Core.ID)
			continue
		}
		switch n.DepExt.Surface {
		case "manifest":
			manifestCount++
			if n.Core.FilePath == "" {
				t.Errorf("manifest dep node %q has empty FilePath; eviction won't work", n.Core.ID)
			}
		case "lock":
			lockCount++
			if n.Core.FilePath == "" {
				t.Errorf("lock dep node %q has empty FilePath; eviction won't work", n.Core.ID)
			}
		default:
			t.Errorf("dep node %q has unexpected surface %q", n.Core.ID, n.DepExt.Surface)
		}
	}

	if manifestCount != 2 {
		t.Errorf("manifest dep nodes: got %d, want 2 (alpha + beta)", manifestCount)
	}
	if lockCount != 2 {
		t.Errorf("lock dep nodes: got %d, want 2 (alpha + beta)", lockCount)
	}
}

// TestRunner_Ingest_DepManifest_NoGoSum_EmitsManifestOnly verifies that a repo
// with go.mod but no go.sum still produces manifest dep.Module nodes and zero
// lock nodes — the missing-lock drift signal.
func TestRunner_Ingest_DepManifest_NoGoSum_EmitsManifestOnly(t *testing.T) {
	root := t.TempDir()

	const modContent = `module github.com/example/no-sum

go 1.21

require github.com/example/alpha v1.0.0
`
	mustWrite(t, filepath.Join(root, "go.mod"), modContent)
	// Intentionally no go.sum.

	parser := &fakeParser{}
	storage := newFakeStorage()
	r := NewRunner(parser, storage)

	ref := core.ArtifactRef{ArtifactID: "github.com/example/no-sum", Branch: "main"}
	if err := r.Ingest(context.Background(), root, ref, 1); err != nil {
		t.Fatalf("Ingest with no go.sum: %v", err)
	}

	var manifestCount, lockCount int
	for _, n := range storage.nodes {
		if n.DepExt == nil {
			continue
		}
		switch n.DepExt.Surface {
		case "manifest":
			manifestCount++
		case "lock":
			lockCount++
		}
	}

	if manifestCount != 1 {
		t.Errorf("manifest dep nodes: got %d, want 1", manifestCount)
	}
	if lockCount != 0 {
		t.Errorf("lock dep nodes: got %d, want 0 (no go.sum)", lockCount)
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
