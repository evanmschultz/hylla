package artifact_test

import (
	"context"
	"errors"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
	"github.com/evanmschultz/hylla/internal/service/artifact"
)

// testRef returns a fixed ArtifactRef used across test cases to ensure the
// service forwards the exact input to the storage port.
func testRef() core.ArtifactRef {
	return core.ArtifactRef{
		ArtifactID: "github.com/example/repo",
		Branch:     "main",
	}
}

// testMeta returns a non-zero ArtifactMeta for seeding FakeStorage.ReadArtifactResult
// on success-path tests. Using a recognisable value makes assertion failures easy
// to diagnose.
func testMeta() ports.ArtifactMeta {
	return ports.ArtifactMeta{
		SourceURL:       "https://github.com/example/repo",
		IngestTimestamp: time.Date(2026, 5, 22, 0, 0, 0, 0, time.UTC),
		ContentHash:     "abc123",
		Description:     "example artifact",
	}
}

// TestArtifact_Get covers the success path (result forwarded, call recorded
// with the exact ref), ErrArtifactNotFound sentinel propagation, and arbitrary
// error propagation. Each sub-test uses a fresh FakeStorage so no state leaks
// between cases.
func TestArtifact_Get(t *testing.T) {
	ctx := context.Background()
	ref := testRef()
	meta := testMeta()

	cases := []struct {
		name string
		// setup populates FakeStorage knobs before the call.
		setup func(f *ports.FakeStorage)
		// wantMeta is the expected ArtifactMeta on the success path. Zero value
		// on error paths.
		wantMeta ports.ArtifactMeta
		// wantErr is the expected error value, or nil on the success path.
		wantErr error
	}{
		{
			// Success path: the service must forward ReadArtifactResult verbatim
			// and record the call with the exact ArtifactRef.
			name: "success returns ReadArtifactResult and records call",
			setup: func(f *ports.FakeStorage) {
				f.ReadArtifactResult = meta
			},
			wantMeta: meta,
			wantErr:  nil,
		},
		{
			// Sentinel error path: ErrArtifactNotFound must be detectable via
			// errors.Is after the service returns it — the service must not wrap
			// or replace the error.
			name: "ErrArtifactNotFound propagated unchanged",
			setup: func(f *ports.FakeStorage) {
				f.ReadArtifactErr = ports.ErrArtifactNotFound
			},
			wantMeta: ports.ArtifactMeta{},
			wantErr:  ports.ErrArtifactNotFound,
		},
		{
			// Arbitrary error path: non-sentinel errors must also be forwarded
			// verbatim — the service must not swallow or rewrap them.
			name: "arbitrary storage error propagated unchanged",
			setup: func(f *ports.FakeStorage) {
				f.ReadArtifactErr = errors.New("storage unavailable")
			},
			wantMeta: ports.ArtifactMeta{},
			wantErr:  errors.New("storage unavailable"),
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			f := ports.NewFakeStorage()
			tc.setup(f)

			svc := artifact.New(f)
			got, err := svc.Get(ctx, ref)

			// ── error assertion ──────────────────────────────────────────────────
			if tc.wantErr != nil {
				if err == nil {
					t.Fatalf("Get: got err nil, want non-nil (%v)", tc.wantErr)
				}
				// Use errors.Is for the sentinel; string comparison for arbitrary errors.
				if errors.Is(tc.wantErr, ports.ErrArtifactNotFound) {
					if !errors.Is(err, ports.ErrArtifactNotFound) {
						t.Fatalf("Get: got err %v, want errors.Is(ErrArtifactNotFound)==true", err)
					}
				} else {
					if err.Error() != tc.wantErr.Error() {
						t.Errorf("Get: err = %q, want %q", err.Error(), tc.wantErr.Error())
					}
				}
				// Zero-value ArtifactMeta is expected on every error path.
				if got != (ports.ArtifactMeta{}) {
					t.Errorf("Get: got non-zero ArtifactMeta on error path: %+v", got)
				}
				// The call is still recorded on error (FakeStorage contract).
				if len(f.ReadArtifactCalls) != 1 {
					t.Fatalf("ReadArtifactCalls: got %d, want 1", len(f.ReadArtifactCalls))
				}
				return
			}

			// ── success path ─────────────────────────────────────────────────────
			if err != nil {
				t.Fatalf("Get: unexpected error: %v", err)
			}

			// Verify the returned metadata equals the configured result.
			if got != tc.wantMeta {
				t.Errorf("Get: got %+v, want %+v", got, tc.wantMeta)
			}

			// Verify the call was recorded with the exact ArtifactRef.
			if len(f.ReadArtifactCalls) != 1 {
				t.Fatalf("ReadArtifactCalls: got %d, want 1", len(f.ReadArtifactCalls))
			}
			rec := f.ReadArtifactCalls[0]
			if rec.Ref != ref {
				t.Errorf("ReadArtifactCalls[0].Ref = %+v, want %+v", rec.Ref, ref)
			}
		})
	}
}

// TestArtifact_New_NilStoragePanics verifies that passing a nil storage to New
// causes a panic with a non-nil recover value. Per the [[fail-loud-always]] rule,
// misconfigured dependency graphs must be caught at startup rather than
// producing opaque nil-pointer dereferences at query time.
func TestArtifact_New_NilStoragePanics(t *testing.T) {
	defer func() {
		r := recover()
		if r == nil {
			t.Fatal("artifact.New(nil): expected panic, got none")
		}
	}()
	_ = artifact.New(nil)
}

// TestArtifact_New_ImplementsInterface is a compile-time assertion expressed as
// a runtime test: it verifies that artifact.New returns a value that satisfies
// the artifact.Artifact interface without a type assertion panic. If the
// interface drifts from the concrete type, this test fails at compile time via
// the var _ Artifact = (*service)(nil) assertion in the production file.
func TestArtifact_New_ImplementsInterface(t *testing.T) {
	f := ports.NewFakeStorage()
	var svc artifact.Artifact = artifact.New(f)
	if svc == nil {
		t.Fatal("artifact.New returned nil")
	}
}

// writeValidNode calls FakeStorage.WriteNode with a minimal valid code.* node
// scoped to ref. It is a test helper for seeding ListArtifacts results because
// FakeStorage.ListArtifacts derives its output from the WriteNodeCalls slice.
// The node passes FakeStorage's validation (Kind starts with "code.", CodeExt
// non-nil, ArtifactRef.ArtifactID non-empty) so it is recorded without error.
func writeValidNode(t *testing.T, f *ports.FakeStorage, ref core.ArtifactRef, id string) {
	t.Helper()
	n := ports.Node{
		Core: ports.NodeCore{
			ID:          id,
			ArtifactRef: ref,
			Kind:        "code.Function",
		},
		CodeExt: &ports.CodeNodeExt{LanguageID: "go"},
	}
	if err := f.WriteNode(context.Background(), n); err != nil {
		t.Fatalf("writeValidNode: %v", err)
	}
}

// TestArtifact_List_ReturnsBothArtifacts verifies that List returns all distinct
// artifact refs that have been written to the store. FakeStorage derives its
// ListArtifacts output from the WriteNodeCalls slice — seeding two nodes with
// different ArtifactRefs yields two entries.
func TestArtifact_List_ReturnsBothArtifacts(t *testing.T) {
	ctx := context.Background()
	ref1 := core.ArtifactRef{ArtifactID: "github.com/example/repo-a", Branch: "main"}
	ref2 := core.ArtifactRef{ArtifactID: "github.com/example/repo-b", Branch: "main"}

	f := ports.NewFakeStorage()
	writeValidNode(t, f, ref1, "pkg/a.FuncA")
	writeValidNode(t, f, ref2, "pkg/b.FuncB")

	svc := artifact.New(f)
	refs, err := svc.List(ctx)
	if err != nil {
		t.Fatalf("List: unexpected error: %v", err)
	}
	if len(refs) != 2 {
		t.Fatalf("List: got %d refs, want 2: %v", len(refs), refs)
	}
	// Order is unspecified; assert both refs are present.
	found := map[core.ArtifactRef]bool{ref1: false, ref2: false}
	for _, r := range refs {
		if _, ok := found[r]; ok {
			found[r] = true
		}
	}
	for ref, ok := range found {
		if !ok {
			t.Errorf("List: ref %v not found in result %v", ref, refs)
		}
	}
}

// TestArtifact_List_EmptyStore_ReturnsEmptySlice verifies that List on an empty
// store returns an empty (non-nil) slice and nil error — absence of artifacts
// is not an error condition per the ListArtifacts port contract.
func TestArtifact_List_EmptyStore_ReturnsEmptySlice(t *testing.T) {
	ctx := context.Background()
	f := ports.NewFakeStorage()
	svc := artifact.New(f)

	refs, err := svc.List(ctx)
	if err != nil {
		t.Fatalf("List: unexpected error on empty store: %v", err)
	}
	if refs == nil {
		t.Fatal("List: got nil slice on empty store, want non-nil empty slice")
	}
	if len(refs) != 0 {
		t.Errorf("List: got %d refs on empty store, want 0: %v", len(refs), refs)
	}
}

// TestArtifact_List_StorageError_Propagated verifies that a storage-layer error
// from ListArtifacts is forwarded unchanged. The service must not swallow or
// rewrap it — callers rely on errors.Is / errors.As to inspect the error.
func TestArtifact_List_StorageError_Propagated(t *testing.T) {
	ctx := context.Background()
	sentinel := errors.New("list artifacts failed")
	f := ports.NewFakeStorage()
	f.ListArtifactsErr = sentinel

	svc := artifact.New(f)
	refs, err := svc.List(ctx)
	if err == nil {
		t.Fatal("List: expected error, got nil")
	}
	if !errors.Is(err, sentinel) {
		t.Errorf("List: err = %v, want errors.Is(sentinel)==true", err)
	}
	if refs != nil {
		t.Errorf("List: got non-nil refs on error path: %v", refs)
	}
}
