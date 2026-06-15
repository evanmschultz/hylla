package gdd

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"testing"

	"github.com/hylla-io/bage/pkg/bage"
)

// fakeEditor is an in-memory fileEditor for unit-testing the coordinator's
// orchestration without a real on-disk Båge session. Each phase records that it
// was called and returns the configured value/error.
type fakeEditor struct {
	prepareErr  error
	commitErr   error
	rollbackErr error
	results     []bage.EditResult

	prepareCalled  bool
	commitCalled   bool
	rollbackCalled bool
}

func (f *fakeEditor) Prepare(_ context.Context, _ []bage.Edit, _ []bage.FileAnchor) (*bage.Plan, error) {
	f.prepareCalled = true
	if f.prepareErr != nil {
		return nil, f.prepareErr
	}
	return &bage.Plan{}, nil
}

func (f *fakeEditor) Commit(_ *bage.Plan) ([]bage.EditResult, error) {
	f.commitCalled = true
	if f.commitErr != nil {
		return nil, f.commitErr
	}
	return f.results, nil
}

func (f *fakeEditor) Rollback(_ *bage.Plan) error {
	f.rollbackCalled = true
	return f.rollbackErr
}

// fakeReIngester records the path it was asked to re-ingest and returns the
// configured error.
type fakeReIngester struct {
	err  error
	path string
	hits int
}

func (f *fakeReIngester) Reingest(_ context.Context, path string) error {
	f.hits++
	f.path = path
	return f.err
}

// kindErr is a self-classifying error so KindOf returns a chosen bage.Kind,
// letting a test drive the classifyFileErr branches without crafting real Båge
// internal errors.
type kindErr struct {
	kind bage.Kind
	msg  string
}

func (e kindErr) Error() string   { return e.msg }
func (e kindErr) Kind() bage.Kind { return e.kind }

var validEdit = GraphEdit{
	Path:    "pkg/foo.go",
	Edits:   []bage.Edit{{NewText: "x"}},
	Anchors: []bage.FileAnchor{{Path: "pkg/foo.go"}},
}

func TestApply_Success_CommitsThenReingests(t *testing.T) {
	want := []bage.EditResult{{Path: "pkg/foo.go", ChangedStart: 1, ChangedEnd: 2}}
	ed := &fakeEditor{results: want}
	ri := &fakeReIngester{}
	c := NewCoordinator(ed, ri)

	got, err := c.Apply(context.Background(), validEdit)
	if err != nil {
		t.Fatalf("Apply: unexpected error: %v", err)
	}
	if !ed.prepareCalled || !ed.commitCalled {
		t.Fatalf("expected prepare+commit called, got prepare=%v commit=%v", ed.prepareCalled, ed.commitCalled)
	}
	if ed.rollbackCalled {
		t.Fatalf("rollback must NOT be called on the success path")
	}
	if ri.hits != 1 || ri.path != validEdit.Path {
		t.Fatalf("expected one reingest of %q, got hits=%d path=%q", validEdit.Path, ri.hits, ri.path)
	}
	if len(got.EditResults) != 1 || got.EditResults[0].ChangedEnd != 2 {
		t.Fatalf("expected the commit EditResults passed through, got %+v", got.EditResults)
	}
}

func TestApply_PrepareConflict_ReturnsErrConflict_NoCommit(t *testing.T) {
	ed := &fakeEditor{prepareErr: kindErr{kind: bage.KindConflict, msg: "ambiguous region"}}
	ri := &fakeReIngester{}
	c := NewCoordinator(ed, ri)

	_, err := c.Apply(context.Background(), validEdit)
	if !errors.Is(err, ErrConflict) {
		t.Fatalf("expected ErrConflict, got %v", err)
	}
	if ed.commitCalled {
		t.Fatalf("commit must NOT run after a prepare failure")
	}
	if ri.hits != 0 {
		t.Fatalf("reingest must NOT run after a prepare failure")
	}
}

func TestApply_CommitDrift_ReturnsErrDrift_AndRollsBack(t *testing.T) {
	ed := &fakeEditor{commitErr: kindErr{kind: bage.KindDrift, msg: "raw_hash drift"}}
	ri := &fakeReIngester{}
	c := NewCoordinator(ed, ri)

	_, err := c.Apply(context.Background(), validEdit)
	if !errors.Is(err, ErrDrift) {
		t.Fatalf("expected ErrDrift, got %v", err)
	}
	if !ed.rollbackCalled {
		t.Fatalf("rollback MUST run after a commit failure")
	}
	if ri.hits != 0 {
		t.Fatalf("reingest must NOT run when commit failed")
	}
}

func TestApply_CommitFailureAndRollbackFailure_JoinsBothErrors(t *testing.T) {
	commitCause := kindErr{kind: bage.KindIO, msg: "disk full"}
	rbCause := errors.New("wal unlink failed")
	ed := &fakeEditor{commitErr: commitCause, rollbackErr: rbCause}
	c := NewCoordinator(ed, &fakeReIngester{})

	_, err := c.Apply(context.Background(), validEdit)
	if err == nil {
		t.Fatal("expected an error joining commit + rollback failures")
	}
	if !errors.Is(err, rbCause) {
		t.Fatalf("expected the rollback cause to be joined onto the error, got %v", err)
	}
}

func TestApply_ReingestFailure_ReturnsErrDrift_FileKept(t *testing.T) {
	// File is already committed; a re-ingest failure is drift, not a file
	// problem — no rollback, loud ErrDrift.
	ed := &fakeEditor{results: []bage.EditResult{{Path: validEdit.Path}}}
	ri := &fakeReIngester{err: errors.New("dgraph unreachable")}
	c := NewCoordinator(ed, ri)

	_, err := c.Apply(context.Background(), validEdit)
	if !errors.Is(err, ErrDrift) {
		t.Fatalf("expected ErrDrift on reingest failure, got %v", err)
	}
	if ed.rollbackCalled {
		t.Fatalf("the committed file MUST be kept — no rollback on reingest failure")
	}
}

func TestApply_Validation_RejectsEmptyInput(t *testing.T) {
	c := NewCoordinator(&fakeEditor{}, &fakeReIngester{})
	cases := []struct {
		name string
		edit GraphEdit
	}{
		{"empty path", GraphEdit{Edits: []bage.Edit{{}}}},
		{"no edits", GraphEdit{Path: "x.go"}},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			if _, err := c.Apply(context.Background(), tc.edit); err == nil {
				t.Fatalf("expected a validation error for %s", tc.name)
			}
		})
	}
}

func TestNewCoordinator_NilSeam_Panics(t *testing.T) {
	cases := []struct {
		name string
		ed   fileEditor
		ri   reIngester
	}{
		{"nil editor", nil, &fakeReIngester{}},
		{"nil reingester", &fakeEditor{}, nil},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			defer func() {
				if recover() == nil {
					t.Fatalf("expected a panic for %s", tc.name)
				}
			}()
			NewCoordinator(tc.ed, tc.ri)
		})
	}
}

// recordingReIngester reloads the file from disk into an in-memory "graph"
// (a single string) so a round-trip test can assert graph == file after Apply,
// proving the coordinator's file-first ordering converges the projection to the
// committed bytes — without a real DGraph.
type recordingReIngester struct {
	graph string
	err   error
}

func (r *recordingReIngester) Reingest(_ context.Context, path string) error {
	if r.err != nil {
		return r.err
	}
	b, err := os.ReadFile(path)
	if err != nil {
		return err
	}
	r.graph = string(b)
	return nil
}

// TestApply_RealBageRoundTrip_GraphMatchesFile drives the coordinator with a
// REAL *bage.Editor over an on-disk fixture (LangText lossless fallback — no
// DGraph, no grammar/LSP needed) and a recording re-ingester. It asserts the
// edit landed in the file AND the re-ingested graph reflects the new bytes with
// no drift (graph == file).
func TestApply_RealBageRoundTrip_GraphMatchesFile(t *testing.T) {
	dir := t.TempDir()
	file := filepath.Join(dir, "note.txt")
	const before = "alpha\nbeta\ngamma\n"
	if err := os.WriteFile(file, []byte(before), 0o644); err != nil {
		t.Fatalf("write fixture: %v", err)
	}

	ed, err := bage.Open(bage.Config{
		Lang:   bage.LangText,
		WALDir: filepath.Join(dir, "wal"),
	})
	if err != nil {
		t.Fatalf("bage.Open: %v", err)
	}
	t.Cleanup(func() { _ = ed.Close() })

	// Build a region-anchored edit over line 2 ("beta") using bage's own
	// resolver so the region_hash is correct, then replace it.
	reg, err := bage.ResolveRange([]byte(before), 2, "", -1, -1)
	if err != nil {
		t.Fatalf("ResolveRange: %v", err)
	}
	reg.Path = file // ResolveRange anchors over src bytes; Prepare reads Region.Path for the live file.
	edit := GraphEdit{
		Path:  file,
		Edits: []bage.Edit{{Region: reg, NewText: "BETA"}},
	}

	ri := &recordingReIngester{}
	c := NewCoordinator(ed, ri)

	res, err := c.Apply(context.Background(), edit)
	if err != nil {
		t.Fatalf("Apply: %v", err)
	}
	if len(res.EditResults) != 1 {
		t.Fatalf("expected one EditResult, got %d", len(res.EditResults))
	}

	onDisk, err := os.ReadFile(file)
	if err != nil {
		t.Fatalf("read back: %v", err)
	}
	const want = "alpha\nBETA\ngamma\n"
	if string(onDisk) != want {
		t.Fatalf("file after edit = %q, want %q", string(onDisk), want)
	}
	// The hard invariant: the graph projection equals the file — no drift.
	if ri.graph != string(onDisk) {
		t.Fatalf("graph %q != file %q (drift)", ri.graph, string(onDisk))
	}
}
